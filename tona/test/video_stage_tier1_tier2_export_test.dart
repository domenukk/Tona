import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/features/studio/video_stage_panel.dart';

import 'test_font_loader.dart';

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group('Tier 1 & Tier 2 Video Integration Tests', () {
    testWidgets(
      'PreferencesModal Video & Stem Export tab renders Video Export buttons (.mp4 and .gif)',
      (WidgetTester tester) async {
        final tempDir = Directory(
          '${Directory.systemTemp.path}/tona_video_test_pref_${DateTime.now().millisecondsSinceEpoch}',
        );
        tempDir.createSync(recursive: true);
        addTearDown(() {
          if (tempDir.existsSync()) {
            tempDir.deleteSync(recursive: true);
          }
        });

        final bridge = TonaRustBridge.open(storageDirPath: tempDir.path);
        final controller = TonaStudioController(
          bridge: bridge,
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(startTelemetryLoop: false);

        tester.view.physicalSize = const Size(1440, 900);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(() {
          tester.view.resetPhysicalSize();
          tester.view.resetDevicePixelRatio();
        });

        await tester.pumpWidget(
          TonaLiveStudioApp(
            controller: controller,
            initialShowCodeEditor: false,
          ),
        );
        await tester.pumpAndSettle();

        // Open Preferences modal
        final prefBtnFinder = find.byKey(AppConstants.preferencesButtonKey);
        expect(prefBtnFinder, findsOneWidget);
        await tester.tap(prefBtnFinder);
        await tester.pumpAndSettle();

        // Switch to Video & Stem Export tab
        final videoExportTabFinder = find.byKey(
          const Key('pref_tab_video_export'),
        );
        expect(videoExportTabFinder, findsOneWidget);
        await tester.tap(videoExportTabFinder);
        await tester.pumpAndSettle();

        // Verify Video Export configuration controls (Tier 1)
        final aspect16x9Finder = find.byKey(
          const Key('pref_video_aspect_16_9'),
        );
        final aspect9x16Finder = find.byKey(
          const Key('pref_video_aspect_9_16'),
        );
        final aspect1x1Finder = find.byKey(const Key('pref_video_aspect_1_1'));
        expect(aspect16x9Finder, findsOneWidget);
        expect(aspect9x16Finder, findsOneWidget);
        expect(aspect1x1Finder, findsOneWidget);

        // Verify aspect ratio switching
        await tester.ensureVisible(aspect9x16Finder);
        await tester.pumpAndSettle();
        await tester.tap(aspect9x16Finder);
        await tester.pumpAndSettle();

        // Verify FPS controls
        final fps30Finder = find.byKey(const Key('pref_video_fps_30'));
        final fps60Finder = find.byKey(const Key('pref_video_fps_60'));
        expect(fps30Finder, findsOneWidget);
        expect(fps60Finder, findsOneWidget);

        await tester.ensureVisible(fps60Finder);
        await tester.pumpAndSettle();
        await tester.tap(fps60Finder);
        await tester.pumpAndSettle();

        // Verify visual preset dropdown
        final presetDropdownFinder = find.byKey(
          const Key('pref_video_preset_dropdown'),
        );
        expect(presetDropdownFinder, findsOneWidget);

        // Verify Video Export buttons
        final mp4BtnFinder = find.byKey(const Key('pref_export_video_mp4_btn'));
        final gifBtnFinder = find.byKey(const Key('pref_export_video_gif_btn'));
        expect(mp4BtnFinder, findsOneWidget);
        expect(gifBtnFinder, findsOneWidget);

        // Verify button labels
        expect(find.text('Export Video (.mp4)'), findsOneWidget);
        expect(find.text('Export Video (.gif)'), findsOneWidget);
      },
    );

    testWidgets('VideoStagePanel renders live viewport and videoStageExportBtn', (
      WidgetTester tester,
    ) async {
      final tempDir = Directory(
        '${Directory.systemTemp.path}/tona_video_test_stage_${DateTime.now().millisecondsSinceEpoch}',
      );
      tempDir.createSync(recursive: true);
      addTearDown(() {
        if (tempDir.existsSync()) {
          tempDir.deleteSync(recursive: true);
        }
      });

      final bridge = TonaRustBridge.open(storageDirPath: tempDir.path);
      final controller = TonaStudioController(
        bridge: bridge,
        initialIsPlaying: false,
      );
      addTearDown(controller.dispose);
      await controller.initialize(startTelemetryLoop: false);

      tester.view.physicalSize = const Size(1440, 900);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(() {
        tester.view.resetPhysicalSize();
        tester.view.resetDevicePixelRatio();
      });

      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: SizedBox(
              width: 1200,
              height: 400,
              child: VideoStagePanel(controller: controller),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      // Verify video stage export button and 5 streamlined selector dropdowns are present
      final exportBtnFinder = find.byKey(
        BottomDetailTrayKeys.videoStageExportBtn,
      );
      expect(exportBtnFinder, findsOneWidget);
      expect(find.text('Export'), findsOneWidget);
      expect(find.byKey(const Key('video_scene_selector')), findsOneWidget);
      expect(
        find.byKey(BottomDetailTrayKeys.videoThemeSelector),
        findsOneWidget,
      );
      expect(find.byKey(const Key('video_scope_selector')), findsOneWidget);
      expect(find.byKey(const Key('video_spectrum_selector')), findsOneWidget);
      expect(find.byKey(const Key('video_mirror_selector')), findsOneWidget);

      // Verify initial fallback painter is displayed when no live GPU frame decoded yet
      expect(find.byType(CustomPaint), findsWidgets);
    });

    test('Controller video bridge methods invoke properly', () async {
      final tempDir = Directory(
        '${Directory.systemTemp.path}/tona_video_test_ctrl_${DateTime.now().millisecondsSinceEpoch}',
      );
      tempDir.createSync(recursive: true);
      addTearDown(() {
        if (tempDir.existsSync()) {
          tempDir.deleteSync(recursive: true);
        }
      });

      final bridge = TonaRustBridge.open(storageDirPath: tempDir.path);
      final controller = TonaStudioController(
        bridge: bridge,
        initialIsPlaying: false,
      );
      addTearDown(controller.dispose);
      await controller.initialize(startTelemetryLoop: false);

      expect(controller.videoSubsystemEnabled, isTrue);
      controller.setVideoSubsystemEnabled(false);
      expect(controller.videoSubsystemEnabled, isFalse);
      controller.setVideoSubsystemEnabled(true);
      expect(controller.videoSubsystemEnabled, isTrue);
    });
  });
}
