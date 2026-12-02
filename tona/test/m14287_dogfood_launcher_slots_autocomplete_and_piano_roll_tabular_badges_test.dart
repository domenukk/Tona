import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/features/live_arranger/live_scene_clip_launcher_grid.dart';

import 'test_font_loader.dart';

final String? _kExplicitScreenshotsDir =
    Platform.environment['TONA_SCREENSHOT_DIR'];

Future<void> _verifyOrMatchGolden(
  WidgetTester tester,
  Key rootKey,
  String fileName,
) async {
  if (_kExplicitScreenshotsDir != null) {
    Directory(_kExplicitScreenshotsDir!).createSync(recursive: true);
    await expectLater(
      find.byKey(rootKey),
      matchesGoldenFile('$_kExplicitScreenshotsDir/$fileName'),
    );
    return;
  }
  final boundary = tester.renderObject<RenderRepaintBoundary>(
    find.byKey(rootKey),
  );
  await tester.runAsync(() async {
    final ui.Image image = await boundary.toImage(pixelRatio: 1.0);
    expect(image.width, equals(1280));
    expect(image.height, equals(800));
    image.dispose();
  });
}

TonaRustBridge _openIsolatedBridge(String tag) {
  final dir = Directory(
    '../target/m14287_test_storage/tona_m14287_${tag}_${DateTime.now().microsecondsSinceEpoch}',
  )..createSync(recursive: true);
  addTearDown(() {
    if (dir.existsSync()) {
      dir.deleteSync(recursive: true);
    }
  });
  return TonaRustBridge.open(storageDirPath: dir.path);
}

void _assertTabularBadgeContainer(
  WidgetTester tester,
  Finder badgeFinder, {
  required String label,
  double? maxWidth,
}) {
  expect(badgeFinder, findsWidgets, reason: 'Expected $label badge');
  for (final element in badgeFinder.evaluate()) {
    final instanceFinder = find.byElementPredicate(
      (Element cand) => identical(cand, element),
    );
    final containerFinder =
        element.widget is Container
            ? instanceFinder
            : find.descendant(
              of: instanceFinder,
              matching: find.byType(Container),
            );
    expect(
      containerFinder,
      findsWidgets,
      reason: '$label must contain a framed Container',
    );
    final container = tester.widget<Container>(containerFinder.first);
    final decoration = container.decoration as BoxDecoration?;
    expect(decoration, isNotNull, reason: '$label must have BoxDecoration');
    final border = decoration!.border as Border?;
    expect(border, isNotNull, reason: '$label must have a hairline Border');
    expect(
      border!.top.width,
      closeTo(0.8, 1e-3),
      reason: '$label must have 0.8px hairline border width',
    );

    final centerFinder = find.descendant(
      of: containerFinder.first,
      matching: find.byWidgetPredicate(
        (Widget w) => w is Center && w.widthFactor == 1.0,
      ),
    );
    expect(
      centerFinder,
      findsWidgets,
      reason: '$label must wrap content in Center(widthFactor: 1.0)',
    );

    if (maxWidth != null) {
      final size = tester.getSize(containerFinder.first);
      expect(
        size.width,
        lessThanOrEqualTo(maxWidth),
        reason:
            '$label width (${size.width}) must be shrink-wrapped <= $maxWidth',
      );
    }

    final textFinder = find.descendant(
      of: containerFinder.first,
      matching: find.byType(Text),
    );
    expect(
      textFinder,
      findsWidgets,
      reason: '$label must contain a Text child',
    );
    final textWidget = tester.widget<Text>(textFinder.first);
    final features = textWidget.style?.fontFeatures ?? const <FontFeature>[];
    expect(
      features.contains(const FontFeature.tabularFigures()),
      isTrue,
      reason: '$label TextStyle must include FontFeature.tabularFigures()',
    );
  }
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  testWidgets(
    'M14.287 Surface 1: LiveSceneClipLauncherGrid & TonaCodeEditorPanel enforce tabular figures and shrink-wrapped Center(widthFactor: 1.0) on live_clip_slot_label_badge_*, autocomplete_popup_label_badge_*, and autocomplete_popup_detail_badge_*',
    (WidgetTester tester) async {
      await tester.binding.setSurfaceSize(const Size(1280, 800));
      tester.view.physicalSize = const Size(1280, 800);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(() async {
        await tester.binding.setSurfaceSize(null);
        tester.view.resetPhysicalSize();
        tester.view.resetDevicePixelRatio();
      });

      final controller = TonaStudioController(
        bridge: _openIsolatedBridge('surface1'),
        initialIsPlaying: false,
      );
      addTearDown(controller.dispose);
      await controller.initialize(
        startTelemetryLoop: false,
        restoreFromDisk: false,
      );

      final monolith = controller.presets.firstWhere(
        (p) => p.id == 'concrete_monolith',
      );
      controller.loadScript(monolith.code, quantized: false);

      await tester.pumpWidget(
        MaterialApp(
          debugShowCheckedModeBanner: false,
          theme: ThemeData.dark(useMaterial3: true),
          home: Scaffold(
            backgroundColor: AppConstants.workbenchBackground,
            body: RepaintBoundary(
              key: const Key('m14287_surface_01'),
              child: SizedBox(
                width: 1280.0,
                height: 800.0,
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: <Widget>[
                    Expanded(
                      flex: 5,
                      child: LiveSceneClipLauncherGrid(controller: controller),
                    ),
                    Container(height: 0.8, color: AppConstants.subtleDivider),
                    Expanded(
                      flex: 6,
                      child: TonaCodeEditorPanel(controller: controller),
                    ),
                  ],
                ),
              ),
            ),
          ),
        ),
      );
      await tester.pump(const Duration(milliseconds: 250));

      final editorField = find.byKey(AppConstants.codeEditorTextFieldKey);
      expect(editorField, findsOneWidget);
      await tester.enterText(editorField, '${controller.sourceCode}\ntem');
      await tester.pump(const Duration(milliseconds: 250));

      expect(
        find.byKey(const Key('code_editor_autocomplete_popup')),
        findsOneWidget,
      );

      final strips = controller.arrangementTrackStrips;
      expect(strips, isNotEmpty);
      for (int sceneIndex = 0; sceneIndex < 2; sceneIndex++) {
        for (final strip in strips.take(3)) {
          _assertTabularBadgeContainer(
            tester,
            find.byKey(
              Key('live_clip_slot_label_badge_${sceneIndex}_${strip.trackId}'),
            ),
            label: 'live_clip_slot_label_badge_${sceneIndex}_${strip.trackId}',
            maxWidth: 200.0,
          );
        }
      }

      final visibleCompletions = controller.completions.take(4).toList();
      expect(visibleCompletions, isNotEmpty);
      for (final item in visibleCompletions) {
        _assertTabularBadgeContainer(
          tester,
          find.byKey(Key('autocomplete_popup_label_badge_${item.label}')),
          label: 'autocomplete_popup_label_badge_${item.label}',
          maxWidth: 220.0,
        );
        _assertTabularBadgeContainer(
          tester,
          find.byKey(Key('autocomplete_popup_detail_badge_${item.label}')),
          label: 'autocomplete_popup_detail_badge_${item.label}',
          maxWidth: 360.0,
        );
      }

      await _verifyOrMatchGolden(
        tester,
        const Key('m14287_surface_01'),
        'iter217_01_live_scene_clip_launcher_slots_and_autocomplete_popup_badges.png',
      );
    },
  );

  testWidgets(
    'M14.287 Surface 2: PianoRollTouchStudio enforces tabular figures on DawPianoKeyboardKey key caps, DawSustainedTailBar pitch badges, and piano_roll_seq_steps_badge_*',
    (WidgetTester tester) async {
      await tester.binding.setSurfaceSize(const Size(1280, 800));
      tester.view.physicalSize = const Size(1280, 800);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(() async {
        await tester.binding.setSurfaceSize(null);
        tester.view.resetPhysicalSize();
        tester.view.resetDevicePixelRatio();
      });

      final controller = TonaStudioController(
        bridge: _openIsolatedBridge('surface2'),
        initialIsPlaying: false,
      );
      addTearDown(controller.dispose);
      await controller.initialize(
        startTelemetryLoop: false,
        restoreFromDisk: false,
      );

      controller.loadScript('''
bpm: 132
lead = PolySynth(waveform: #saw, cutoff: 1800hz, res: 0.35)
#main 4bars {
  lead [C4 ~ ~ G4 E4 _ C4 _]
}
''', quantized: false);

      await tester.pumpWidget(
        MaterialApp(
          debugShowCheckedModeBanner: false,
          theme: ThemeData.dark(useMaterial3: true),
          home: Scaffold(
            backgroundColor: AppConstants.workbenchBackground,
            body: RepaintBoundary(
              key: const Key('m14287_surface_02'),
              child: SizedBox(
                width: 1280.0,
                height: 800.0,
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: <Widget>[
                    const SizedBox(
                      width: 96.0,
                      height: 22.0,
                      child: DawSustainedTailBar(pitchName: 'C4'),
                    ),
                    Expanded(
                      child: PianoRollTouchStudio(controller: controller),
                    ),
                  ],
                ),
              ),
            ),
          ),
        ),
      );
      await tester.pump(const Duration(milliseconds: 250));
      await tester.pumpAndSettle();

      _assertTabularBadgeContainer(
        tester,
        find.byKey(const Key('piano_roll_seq_steps_badge_0')),
        label: 'piano_roll_seq_steps_badge_0',
        maxWidth: 80.0,
      );

      final keyWidgets = find.byType(DawPianoKeyboardKey);
      expect(keyWidgets, findsWidgets);
      for (final element in keyWidgets.evaluate().take(6)) {
        final keyInstance = find.byElementPredicate(
          (Element cand) => identical(cand, element),
        );
        final keyTextFinder = find.descendant(
          of: keyInstance,
          matching: find.byType(Text),
        );
        expect(keyTextFinder, findsWidgets);
        final keyCapText = tester.widget<Text>(keyTextFinder.first);
        final keyCapFeatures =
            keyCapText.style?.fontFeatures ?? const <FontFeature>[];
        expect(
          keyCapFeatures.contains(const FontFeature.tabularFigures()),
          isTrue,
          reason:
              'DawPianoKeyboardKey key cap TextStyle must include FontFeature.tabularFigures()',
        );
      }

      _assertTabularBadgeContainer(
        tester,
        find.byType(DawSustainedTailBar),
        label: 'DawSustainedTailBar',
        maxWidth: 340.0,
      );

      await _verifyOrMatchGolden(
        tester,
        const Key('m14287_surface_02'),
        'iter217_02_piano_roll_key_caps_sustained_tails_and_seq_steps_tabular_badges.png',
      );
    },
  );
}
