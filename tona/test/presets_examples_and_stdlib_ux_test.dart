import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/foundation.dart'
    show TargetPlatform, debugDefaultTargetPlatformOverride;
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/studio_bridge_web.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/models/studio_models.dart';
import 'package:tona/src/features/browser/browser_models.dart';
import 'package:tona/src/features/browser/left_collapsible_browser.dart';
import 'package:tona/src/features/palette/command_palette_modal.dart';
import 'package:tona/src/features/studio/preset_browser_dialog.dart';

class _NoopWorkerTransport implements WebWorkerTransport {
  final StreamController<Object?> _ctrl = StreamController<Object?>.broadcast();

  @override
  Stream<Object?> get onMessage => _ctrl.stream;

  @override
  void postMessage(Object message) {}

  @override
  void terminate() {
    _ctrl.close();
  }
}

class _RecordingWebBridge extends StudioBridgeWeb {
  _RecordingWebBridge()
    : super(projectId: 'test_presets_ux', transport: _NoopWorkerTransport());

  final List<Map<String, dynamic>> sentCommands = <Map<String, dynamic>>[];

  @override
  Future<Map<String, dynamic>> executeCommand(
    Map<String, dynamic> command,
  ) async {
    sentCommands.add(Map<String, dynamic>.from(command));
    final cmd = command['cmd'] as String?;
    if (cmd == 'list_user_device_presets') {
      return <String, dynamic>{
        'status': 'user_device_presets',
        'presets': <Map<String, dynamic>>[
          <String, dynamic>{
            'name': 'Native Hydrated Warmth',
            'device_type': 'Compressor',
            'args': 'thresh: -16db, ratio: 3.0',
            'category': 'User',
            'description': 'Restored from disk',
          },
        ],
        'saved': false,
      };
    }
    if (cmd == 'list_user_song_presets') {
      return <String, dynamic>{
        'status': 'user_song_presets',
        'presets': const <Map<String, dynamic>>[],
        'saved': false,
      };
    }
    if (cmd == 'get_module_catalog') {
      return <String, dynamic>{
        'status': 'catalog',
        'modules': const <Map<String, dynamic>>[],
        'scales': const <String>['minor'],
        'presets': const <Map<String, dynamic>>[],
        'library': const <Map<String, dynamic>>[
          <String, dynamic>{
            'name': 'WarmStrings',
            'kind': 'instrument',
            'group': 'instruments',
            'topic': 'strings',
            'summary': 'Lush ensemble string pad',
            'aliases': <String>['strings'],
          },
          <String, dynamic>{
            'name': 'telephone',
            'kind': 'fx_chain',
            'group': 'fx',
            'topic': 'tone_shapers',
            'summary': 'Band-limited lo-fi telephone filter',
            'aliases': <String>[],
          },
        ],
      };
    }
    return <String, dynamic>{'status': 'ok'};
  }
}

TonaRustBridge _disconnectedBridge() =>
    TonaRustBridge.open(explicitLibraryPath: '/nonexistent_test_lib_tona');

void main() {
  group('Presets, Examples Catalog, Stdlib Browser, and Platform Shortcuts', () {
    test(
      'Expanded factory device presets cover core devices with brand-free names',
      () {
        for (final String deviceType in const <String>[
          'Compressor',
          'Distortion',
          'Eq',
          'TapeEffect',
          'StereoImager',
          'Limiter',
          'Bitcrusher',
          'Drum',
          'Granular',
          'PolySynth',
          'ElectricPiano',
          'Reverb',
          'LadderFilter',
          'Delay',
          'Chorus',
        ]) {
          final presets = getBuiltInDevicePresets(deviceType);
          expect(
            presets.length,
            greaterThanOrEqualTo(2),
            reason: '$deviceType must provide multiple curated factory presets',
          );
          for (final DevicePreset p in presets) {
            expect(p.args.trim(), isNotEmpty, reason: '${p.name} missing args');
            expect(p.name.contains('Stage 73'), isFalse);
          }
        }
      },
    );

    test(
      'Generated assets/examples_catalog.json contains all playable examples and resolves multi-file refs',
      () {
        final file = File('assets/examples_catalog.json');
        expect(file.existsSync(), isTrue);
        final decoded =
            jsonDecode(file.readAsStringSync()) as Map<String, dynamic>;
        final shared = (decoded['shared_files'] as Map<String, dynamic>).map(
          (k, v) => MapEntry(k, v.toString()),
        );
        final rawExamples = decoded['examples'] as List<dynamic>;
        expect(rawExamples.length, greaterThanOrEqualTo(90));

        final entries = <TonaPresetEntry>[
          for (final Object? raw in rawExamples)
            TonaPresetEntry.fromJson(
              raw! as Map<String, dynamic>,
              defaultSourceKind: TonaPresetSourceKind.example,
              sharedFiles: shared,
            ),
        ];

        final eurodance = entries.firstWhere(
          (e) => e.relPath.endsWith('every_heartbeat_tonight_eurodance.tona'),
        );
        expect(eurodance.isMultiFile, isTrue);
        expect(
          eurodance.workspaceFiles.containsKey('lib/every_heartbeat_rack.tona'),
          isTrue,
        );

        final epos = entries.firstWhere(
          (e) => e.relPath.endsWith('prometheus_lattice_epos.tona'),
        );
        expect(epos.workspaceFiles.length, greaterThanOrEqualTo(13));
        expect(epos.workspaceFiles.containsKey('lib/leitmotifs.tona'), isTrue);
      },
    );

    test(
      'Native startup hydrates persisted user_device_presets without preferencesJson',
      () async {
        final webBridge = _RecordingWebBridge();
        final controller = TonaStudioController(
          bridge: _disconnectedBridge(),
          webBridge: webBridge,
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize();

        final hydrated = controller.deviceChain.userDevicePresetsForType(
          'Compressor',
        );
        expect(hydrated.length, 1);
        expect(hydrated.first.name, 'Native Hydrated Warmth');
        expect(hydrated.first.args, 'thresh: -16db, ratio: 3.0');
      },
    );

    testWidgets(
      'DevicePresetBrowserDialog displays Delete button for user presets only and invokes onDeletePreset',
      (WidgetTester tester) async {
        final deleted = <String>[];
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: DevicePresetBrowserDialog(
                deviceType: 'Compressor',
                initialPresets: const <DevicePreset>[
                  DevicePreset(
                    name: 'My Punchy Bus',
                    deviceType: 'Compressor',
                    args: 'thresh: -15db, ratio: 4.0',
                    category: 'User',
                    description: 'User saved preset',
                    isUser: true,
                  ),
                ],
                onDeletePreset: (DevicePreset p) => deleted.add(p.name),
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        expect(
          find.byKey(const Key('delete_device_preset_btn_My Punchy Bus')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('delete_device_preset_btn_Bus Glue')),
          findsNothing,
        );

        await tester.tap(
          find.byKey(const Key('delete_device_preset_btn_My Punchy Bus')),
        );
        await tester.pumpAndSettle();

        expect(deleted, equals(<String>['My Punchy Bus']));
        expect(find.text('My Punchy Bus'), findsNothing);
      },
    );

    testWidgets(
      'PresetBrowserDialog saves current song preset, filters Saved/Examples, loads multi-file examples, and deletes saved presets',
      (WidgetTester tester) async {
        final webBridge = _RecordingWebBridge();
        final controller = TonaStudioController(
          bridge: _disconnectedBridge(),
          webBridge: webBridge,
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await tester.runAsync(() async {
          await controller.initialize();
          await controller.loadBundledExamplesCatalog();
        });

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(body: PresetBrowserDialog(controller: controller)),
          ),
        );
        await tester.pumpAndSettle();

        expect(find.byKey(const Key('btn_save_song_preset')), findsOneWidget);
        expect(
          find.byKey(const Key('preset_filter_chip_saved')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('preset_filter_chip_examples')),
          findsOneWidget,
        );

        // Save current song as a user song preset.
        await tester.tap(find.byKey(const Key('btn_save_song_preset')));
        await tester.pumpAndSettle();
        await tester.enterText(
          find.byKey(const Key('input_song_preset_name')),
          'Midnight Sketch',
        );
        await tester.tap(find.byKey(const Key('btn_confirm_save_song_preset')));
        await tester.pumpAndSettle();

        expect(
          controller.userSongPresets.any((p) => p.name == 'Midnight Sketch'),
          isTrue,
        );
        final savedId = controller.userSongPresets.first.id;
        expect(
          find.byKey(Key('delete_song_preset_btn_$savedId')),
          findsOneWidget,
        );

        // Delete the saved song preset.
        await tester.tap(find.byKey(Key('delete_song_preset_btn_$savedId')));
        await tester.pumpAndSettle();
        expect(controller.userSongPresets, isEmpty);

        // Verify loading a multi-file example sends workspace_files to load_script.
        final multi = controller.examplePresets.firstWhere(
          (e) => e.isMultiFile,
        );
        webBridge.sentCommands.clear();
        controller.loadPreset(multi);
        final loadCmd = webBridge.sentCommands.firstWhere(
          (c) => c['cmd'] == 'load_script',
        );
        expect(loadCmd['workspace_files'], isA<Map<String, String>>());
        expect((loadCmd['workspace_files'] as Map).isNotEmpty, isTrue);
      },
    );

    testWidgets(
      'LeftCollapsibleBrowser exposes stdlib instrument and FX presets cleanly',
      (WidgetTester tester) async {
        final webBridge = _RecordingWebBridge();
        final controller = TonaStudioController(
          bridge: _disconnectedBridge(),
          webBridge: webBridge,
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize();

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: LeftCollapsibleBrowser(
                controller: controller,
                initialExpanded: true,
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        await tester.tap(find.byKey(LeftCollapsibleBrowserKeys.tabPresets));
        await tester.pumpAndSettle();

        final fxPresetsPill = find.byKey(
          const Key('browser_category_pill_FX Presets'),
        );
        expect(fxPresetsPill, findsOneWidget);
        await tester.tap(fxPresetsPill);
        await tester.pumpAndSettle();
        expect(find.text('telephone'), findsOneWidget);
        expect(find.text('Warm Strings'), findsNothing);

        await tester.tap(find.byKey(LeftCollapsibleBrowserKeys.tabInstruments));
        await tester.pumpAndSettle();

        final stringsPill = find.byKey(
          const Key('browser_category_pill_Strings'),
        );
        await tester.ensureVisible(stringsPill);
        await tester.pumpAndSettle();
        await tester.tap(stringsPill);
        await tester.pumpAndSettle();
        expect(find.text('Warm Strings'), findsOneWidget);
      },
    );

    test('formatShortcutBadge uses Ctrl on Linux and Cmd on macOS', () {
      debugDefaultTargetPlatformOverride = TargetPlatform.linux;
      try {
        expect(formatShortcutBadge('Meta+KeyE'), equals('Ctrl+E'));
        expect(formatShortcutBadge('Meta+KeyL'), equals('Ctrl+L'));
      } finally {
        debugDefaultTargetPlatformOverride = null;
      }

      debugDefaultTargetPlatformOverride = TargetPlatform.macOS;
      try {
        expect(formatShortcutBadge('Meta+KeyE'), equals('Cmd+E'));
        expect(formatShortcutBadge('Meta+KeyL'), equals('Cmd+L'));
      } finally {
        debugDefaultTargetPlatformOverride = null;
      }
    });

    testWidgets(
      'Native Rust FFI loads multi-file examples with live tracks and persists user song & device presets across cold restart',
      (WidgetTester tester) async {
        final tmpDir = Directory.systemTemp.createTempSync(
          'tondaw_native_ffi_e2e_',
        );
        addTearDown(() {
          if (tmpDir.existsSync()) {
            tmpDir.deleteSync(recursive: true);
          }
        });

        final TonaRustBridge b1 = TonaRustBridge.open(
          storageDirPath: tmpDir.path,
        );
        expect(
          b1.isNativeFfiBound,
          isTrue,
          reason: 'Expected compiled libtonalang.so FFI binding',
        );
        final TonaStudioController c1 = TonaStudioController(
          bridge: b1,
          initialIsPlaying: false,
        );
        var b1Disposed = false;
        addTearDown(() {
          if (!b1Disposed) {
            c1.dispose();
            b1.dispose();
          }
        });

        await tester.runAsync(() async {
          await c1.initialize();
          await c1.loadBundledExamplesCatalog();
        });

        final eurodance = c1.examplePresets.firstWhere(
          (e) => e.id.contains('every_heartbeat'),
        );
        expect(eurodance.isMultiFile, isTrue);

        c1.loadPreset(eurodance);
        final trackIds =
            c1.arrangementTrackStrips.map((s) => s.trackId).toList();
        expect(
          trackIds,
          containsAll(<String>['diva_vox', 'euro_bass', 'kick_body']),
        );
        expect(
          File(
            '${tmpDir.path}/workspace/lib/every_heartbeat_rack.tona',
          ).existsSync(),
          isTrue,
        );

        // Save both a user song preset (with companion workspace_files) and a user device preset.
        c1.saveUserSongPreset(name: 'Native Restart Eurodance');
        c1.deviceChain.saveUserDevicePreset(
          name: 'Native Punch Comp',
          deviceType: 'Compressor',
          args: 'threshold_db: -18.db, ratio: 4.0',
        );
        expect(
          c1.userSongPresets.any((p) => p.name == 'Native Restart Eurodance'),
          isTrue,
        );
        expect(
          c1.deviceChain
              .userDevicePresetsForType('Compressor')
              .any((p) => p.name == 'Native Punch Comp'),
          isTrue,
        );

        // Tear down first instance completely and cold-start a fresh native FFI instance on tmpDir.
        c1.dispose();
        b1.dispose();
        b1Disposed = true;

        final b2 = TonaRustBridge.open(storageDirPath: tmpDir.path);
        final c2 = TonaStudioController(bridge: b2, initialIsPlaying: false);
        addTearDown(() {
          c2.dispose();
          b2.dispose();
        });
        await tester.runAsync(() async {
          await c2.initialize();
        });

        // Cold restart preserves multi-file imported tracks AND both user preset stores!
        final coldTracks =
            c2.arrangementTrackStrips.map((s) => s.trackId).toList();
        expect(
          coldTracks,
          containsAll(<String>['diva_vox', 'euro_bass', 'kick_body']),
        );
        expect(
          c2.userSongPresets.any((p) => p.name == 'Native Restart Eurodance'),
          isTrue,
        );
        expect(
          c2.deviceChain
              .userDevicePresetsForType('Compressor')
              .any((p) => p.name == 'Native Punch Comp'),
          isTrue,
        );

        final savedSongId =
            c2.userSongPresets
                .firstWhere((p) => p.name == 'Native Restart Eurodance')
                .id;
        c2.deleteUserSongPreset(
          id: savedSongId,
          name: 'Native Restart Eurodance',
        );
        c2.deviceChain.deleteUserDevicePreset(
          name: 'Native Punch Comp',
          deviceType: 'Compressor',
        );
        expect(c2.userSongPresets, isEmpty);
        expect(c2.deviceChain.userDevicePresetsForType('Compressor'), isEmpty);
      },
    );
  });
}
