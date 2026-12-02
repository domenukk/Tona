import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';
import 'package:tona/src/features/browser/browser_models.dart';
import 'package:tona/src/features/live_performance/tona_rack_web_iframe.dart';
import 'package:tona/src/features/preferences/theme_manager.dart';
import 'package:tona/src/features/studio/hardware_device_rack_strip.dart';

import 'test_font_loader.dart';

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group('TonaRack Web Plugin & Project Tree ZIP Drop', () {
    test('Browser catalog exposes cross-platform TonaRack Modular item', () {
      final item = defaultBrowserCatalog.firstWhere(
        (BrowserItem b) =>
            b.id == StudioEmbeddedPluginKeys.tonaRackBrowserItemId,
      );
      expect(item.name, equals('TonaRack Modular'));
      expect(item.moduleType, equals('Clap'));
      expect(item.category, equals('Synths'));
      final webCatalog = browserCatalogForPlatform(isWebPlatform: true);
      expect(
        webCatalog.any(
          (BrowserItem b) =>
              b.id == StudioEmbeddedPluginKeys.tonaRackBrowserItemId,
        ),
        isTrue,
      );
      expect(
        webCatalog.any((BrowserItem b) => isNativeOnlyPluginModuleName(b.id)),
        isFalse,
      );
    });

    test(
      'OS file drop recognizes .zip project tree archives via Rust SSoT',
      () {
        expect(
          classifyOsDropFileName('my_song.zip'),
          equals(OsDropFileKind.projectTreeZip),
        );
        expect(
          StudioFileExtensions.defaultMimeForFileName('my_song.ZIP'),
          equals(StudioFileExtensions.mimeProjectTreeZip),
        );
        expect(isSupportedOsProjectTreeZipFileName('my_song.zip'), isTrue);
        expect(isSupportedOsProjectBundleFileName('my_song.zip'), isTrue);
        expect(isSupportedOsProjectBundleFileName('my_song.tona'), isTrue);
        expect(isSupportedOsProjectTreeZipFileName('kick.wav'), isFalse);
        expect(
          StudioEmbeddedPluginKeys.isTonaRackReference(
            StudioEmbeddedPluginKeys.tonaRackClapFile,
          ),
          isTrue,
        );
        expect(
          StudioEmbeddedPluginKeys.isTonaRackReference('ThirdParty.vst3'),
          isFalse,
        );
      },
    );

    test(
      'Rust bridge saves pretty sidecar patch JSON under patches/ and keeps main.tona clean',
      () async {
        final dir = Directory.systemTemp.createTempSync('tonarack_sidecar_');
        addTearDown(() {
          if (dir.existsSync()) dir.deleteSync(recursive: true);
        });
        const initial =
            'bpm: 128\n\nrack = Clap("TonaRack.clap")\n\nrack > out\n';
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(storageDirPath: dir.path),
          initialScript: initial,
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );
        controller.loadScript(initial, quantized: false);

        expect(await controller.getTonaRackPatch('rack'), isNull);

        const patchV1 =
            '{"version":1,"nodes":[{"id":"synth","module":"Poly Synth"}],"wires":[]}';
        await controller.saveTonaRackPatch('rack', patchV1);
        expect(
          controller.sourceCode,
          contains(
            '${StudioEmbeddedPluginKeys.paramPatch}: '
            '"${StudioEmbeddedPluginKeys.patchDirPrefix}rack${StudioEmbeddedPluginKeys.patchFileSuffix}"',
          ),
        );
        expect(controller.sourceCode.contains(r'\"'), isFalse);
        final loadedV1 = await controller.getTonaRackPatch('rack');
        expect(loadedV1, isNotNull);
        expect(loadedV1, contains('"Poly Synth"'));
        expect(loadedV1, contains('\n'));

        const patchV2 =
            '{"version":1,"nodes":[{"id":"synth","module":"Poly Synth"},{"id":"filt","module":"Ladder Filter","params":{"cutoff":2400.0}}],"wires":[{"from_node":"synth","from_port":"out","to_node":"filt","to_port":"in"}]}';
        await controller.saveTonaRackPatch('rack', patchV2);
        final loadedV2 = await controller.getTonaRackPatch('rack');
        expect(loadedV2, contains('2400.0'));
        expect(
          RegExp(
            '${StudioEmbeddedPluginKeys.paramPatch}:',
          ).allMatches(controller.sourceCode).length,
          equals(1),
        );
        expect(
          resolveTonaRackEmbedUrl('42', isDark: true),
          contains(
            '${StudioEmbeddedPluginKeys.embedThemeQueryParam}=${StudioEmbeddedPluginKeys.themeDark}',
          ),
        );
      },
    );

    testWidgets(
      'On Web, TonaRack plugin opens embedded Live Plugin Window while generic third-party Vst3 stays Desktop Only',
      (WidgetTester tester) async {
        final dir = Directory.systemTemp.createTempSync('tonarack_web_plugin_');
        addTearDown(() {
          if (dir.existsSync()) dir.deleteSync(recursive: true);
        });
        const script = '''
bpm: 128
tonarack = Clap("TonaRack.clap")

#intro 4bars {
    tonarack [C4 E4 G4 B4]
}
''';
        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(storageDirPath: dir.path),
          initialScript: script,
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );

        const devices = <DeviceEntry>[
          DeviceEntry(
            id: DeviceId(201),
            deviceType: 'Clap',
            slotIndex: 0,
            bypassed: false,
            params: <ParamEntry>[ParamEntry(id: ParamId(1), value: 1400.0)],
          ),
          DeviceEntry(
            id: DeviceId(202),
            deviceType: 'Vst3',
            slotIndex: 1,
            bypassed: false,
            params: <ParamEntry>[],
          ),
        ];

        await tester.binding.setSurfaceSize(const Size(1280.0, 800.0));
        addTearDown(() => tester.binding.setSurfaceSize(null));

        controller.selectInstrument('tonarack');
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: HardwareDeviceRackStrip(
                controller: controller,
                studioTheme: StudioThemeData.nordicObsidian,
                isWebPlatform: true,
                devices: <DeviceEntry>[devices.first],
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        final openBtn = find.byKey(const Key('device_open_plugin_gui_201'));
        expect(openBtn, findsOneWidget);
        expect(
          find.byKey(const Key('device_plugin_web_desktop_only_201')),
          findsNothing,
        );

        await tester.tap(openBtn);
        await tester.pumpAndSettle();

        expect(
          find.byKey(const Key('remote_vst_plugin_dialog_201')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('tonarack_embedded_surface_201')),
          findsOneWidget,
        );

        // Toggle cleanly to Vector Controls rotary knobs and close.
        await tester.tap(find.byKey(const Key('remote_vst_mode_toggle_btn')));
        await tester.pumpAndSettle();
        expect(
          find.byKey(const Key('tonarack_embedded_surface_201')),
          findsNothing,
        );

        await tester.tap(find.byKey(const Key('remote_vst_plugin_close_btn')));
        await tester.pumpAndSettle();
        expect(
          find.byKey(const Key('remote_vst_plugin_dialog_201')),
          findsNothing,
        );

        // Generic third-party VST3 track on Web stays Desktop Only.
        controller.loadScript(
          'bpm: 128\next_synth = Vst3("ThirdParty.vst3")\n',
          quantized: false,
        );
        controller.selectInstrument('ext_synth');
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: HardwareDeviceRackStrip(
                controller: controller,
                studioTheme: StudioThemeData.nordicObsidian,
                isWebPlatform: true,
                devices: <DeviceEntry>[devices.last],
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();
        expect(
          find.byKey(const Key('device_plugin_web_desktop_only_202')),
          findsOneWidget,
        );
      },
    );
  });
}
