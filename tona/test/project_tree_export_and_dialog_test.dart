import 'dart:io';
import 'dart:typed_data';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/features/export/project_file_tree_dialog.dart';

TonaStudioController _createController() {
  final dir = Directory.systemTemp.createTempSync('tona_tree_ui_test_');
  addTearDown(() {
    if (dir.existsSync()) dir.deleteSync(recursive: true);
  });
  final controller = TonaStudioController(
    bridge: TonaRustBridge.open(storageDirPath: dir.path),
    initialIsPlaying: false,
  );
  addTearDown(controller.dispose);
  return controller;
}

void main() {
  testWidgets(
    'Project File Tree dialog lists Rust-exploded main.tona + tracks/*.tona and exports/imports valid ZIP round-trip',
    (WidgetTester tester) async {
      tester.view.physicalSize = const Size(1280, 800);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      final controller = _createController();
      // Default workspaceTrackFiles stays single-file ['main.tona'] for backward compatibility.
      expect(controller.workspaceTrackFiles, equals(<String>['main.tona']));

      // 1. Export Project Tree (.zip) via controller and verify ZIP magic + contents.
      final exported = await controller.exportProjectTreeZip(
        title: 'Starter Groove',
      );
      expect(exported.zipBytes.length, greaterThan(100));
      expect(exported.zipBytes[0], equals(0x50)); // 'P'
      expect(exported.zipBytes[1], equals(0x4B)); // 'K'
      expect(exported.rootDirName, equals('starter_groove'));
      expect(exported.trackCount, greaterThanOrEqualTo(4));
      expect(exported.entryNames, contains('starter_groove/main.tona'));
      expect(exported.entryNames, contains('starter_groove/project.json'));
      expect(
        exported.entryNames.any((e) => e.startsWith('starter_groove/tracks/')),
        isTrue,
      );

      // 2. Fetch read-only canonical tree snapshot & mount Project File Tree dialog.
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: StudioThemeScope(
              theme: controller.themeManager.theme,
              themeManager: controller.themeManager,
              child: Builder(
                builder:
                    (BuildContext ctx) => ElevatedButton(
                      key: const Key('open_tree_dialog_btn'),
                      onPressed:
                          () => showProjectFileTreeDialog(
                            ctx,
                            controller: controller,
                          ),
                      child: const Text('Open Tree'),
                    ),
              ),
            ),
          ),
        ),
      );
      await tester.tap(find.byKey(const Key('open_tree_dialog_btn')));
      await tester.pumpAndSettle();

      expect(find.byKey(const Key('project_file_tree_dialog')), findsOneWidget);
      expect(
        find.byKey(const Key('project_tree_entry_main.tona')),
        findsOneWidget,
      );
      expect(
        find.byKey(const Key('project_tree_entry_project.json')),
        findsOneWidget,
      );
      expect(
        find.byKey(const Key('project_tree_entry_tracks/lead.tona')),
        findsOneWidget,
      );

      await tester.tap(
        find.byKey(const Key('project_tree_entry_tracks/lead.tona')),
      );
      await tester.pumpAndSettle();
      final preview = tester.widget<SelectableText>(
        find.byKey(const Key('project_file_tree_preview_text')),
      );
      expect(preview.data, contains('lead ='));

      // 3. Round-trip import exported ZIP into a fresh controller.
      final fresh = _createController();
      fresh.loadScript('bpm: 90\nx = Drum(#kick)\n', quantized: false);
      expect(fresh.lens.bpm, closeTo(90.0, 0.1));
      final ok = await fresh.importProjectTreeZip(exported.zipBytes);
      expect(ok, isTrue);
      expect(fresh.lens.bpm, closeTo(76.0, 0.1));
      expect(
        fresh.lens.instruments.map((i) => i.instrumentId),
        containsAll(<String>['kick', 'warm_bass', 'lead']),
      );
    },
  );

  testWidgets(
    'Export Studio dialog renders Project Tree (.zip) tile and saves ZIP bytes',
    (WidgetTester tester) async {
      tester.view.physicalSize = const Size(1280, 800);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      String? savedName;
      Uint8List? savedBytes;
      StudioExportFileSaver.onFileSavedForTesting = (
        String filename,
        List<int> bytes,
        String mimeType,
      ) {
        savedName = filename;
        savedBytes = Uint8List.fromList(bytes);
      };
      addTearDown(() => StudioExportFileSaver.onFileSavedForTesting = null);

      final controller = _createController();
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: StudioThemeScope(
              theme: controller.themeManager.theme,
              themeManager: controller.themeManager,
              child: ExportStudioModal(controller: controller),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      await tester.tap(find.byKey(const Key('export_studio_tab_import')));
      await tester.pumpAndSettle();

      final tile = find.byKey(const Key('export_studio_project_tree_zip_btn'));
      expect(tile, findsOneWidget);
      expect(
        find.byKey(const Key('export_studio_import_tree_zip_btn')),
        findsOneWidget,
      );

      await tester.tap(tile);
      await tester.pumpAndSettle();

      expect(savedName, endsWith('.zip'));
      expect(savedBytes, isNotNull);
      expect(savedBytes!.length, greaterThan(100));
      expect(savedBytes![0], equals(0x50));
      expect(savedBytes![1], equals(0x4B));
    },
  );
}
