import 'dart:io';
import 'dart:math' as math;

import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/models/studio_models.dart';
import 'package:tona/src/core/widgets/editor_zoom_surface.dart';
import 'package:tona/src/features/browser/browser_models.dart';
import 'package:tona/src/features/browser/left_collapsible_browser.dart';
import 'package:tona/src/features/live_arranger/live_scene_clip_launcher_grid.dart';
import 'package:tona/src/features/sequencer/drum_and_euclidean_matrix_panel.dart';
import 'package:tona/src/features/studio/center_arrangement_timeline.dart';
import 'package:tona/src/features/studio/instrument_library_picker_dialog.dart';
import 'package:tona/src/features/studio/mobile_pad_performance_view.dart';

const String _kBlankSongScript = '''
bpm: 124
root: C3
scale: #minor
''';

const String _kDrumAndBassSong = '''
bpm: 128
root: A2
scale: #minor

kick = Drum(#kick)
snare = Drum(#snare)
hat = Drum(#hat)
sub = SubBass()

#intro 4bars {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    hat [x x x x  x x x x  x x x x  x x x x]
    sub [A2 _ _ _  A2 _ C3 _]
}

#drop 4bars {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    sub [A2 _ G2 _  E2 _ G2 _]
}

mix {
    kick 0db
    snare -1db
    hat -4db
    sub -2db
}

song {
    #intro
    #drop
}
''';

const double _kMinLiveToggleWidth = 26.0;
const double _kMinLiveToggleHeight = 28.0;
const double _kMinThumbLabelHeight = 32.0;
const double _kMinThumbFaderTouchWidth = 36.0;

TonaStudioController _openController(String script) {
  final dir = Directory.systemTemp.createTempSync('tona_touch_fills_test_');
  addTearDown(() {
    if (dir.existsSync()) dir.deleteSync(recursive: true);
  });
  final controller = TonaStudioController(
    bridge: TonaRustBridge.open(storageDirPath: dir.path),
    initialIsPlaying: false,
  );
  addTearDown(controller.dispose);
  controller.loadScript(script);
  return controller;
}

void _setViewport(WidgetTester tester, Size size) {
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() {
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });
}

void main() {
  group('Web PointerScaleEvent dampening', () {
    test('matches discrete wheel base and stays monotonic for pinch', () {
      final zoomInNotch = computePointerScaleZoomFactor(math.exp(0.5));
      expect(zoomInNotch, closeTo(kEditorWheelZoomBase, 1e-4));

      final zoomOutNotch = computePointerScaleZoomFactor(math.exp(-0.5));
      expect(zoomOutNotch, closeTo(1.0 / kEditorWheelZoomBase, 1e-4));

      final fineInSmall = computePointerScaleZoomFactor(1.02);
      final fineInMed = computePointerScaleZoomFactor(1.06);
      expect(fineInSmall, greaterThan(1.0));
      expect(fineInMed, greaterThan(fineInSmall));
      expect(fineInMed, lessThan(1.06));

      expect(computePointerScaleZoomFactor(double.nan), equals(1.0));
      expect(computePointerScaleZoomFactor(0.0), equals(1.0));
      expect(computePointerScaleZoomFactor(-2.0), equals(1.0));
      expect(
        computePointerScaleZoomFactor(50.0),
        equals(kEditorWheelMaxScaleFactor),
      );
      expect(
        computePointerScaleZoomFactor(0.01),
        equals(kEditorWheelMinScaleFactor),
      );
    });

    testWidgets('EditorZoomSurface dampens dispatched PointerScaleEvent', (
      WidgetTester tester,
    ) async {
      final receivedFactors = <double>[];
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: SizedBox(
              width: 400.0,
              height: 200.0,
              child: EditorZoomSurface(
                onHorizontalZoom: (double _, double factor) {
                  receivedFactors.add(factor);
                },
                child: const SizedBox.expand(),
              ),
            ),
          ),
        ),
      );

      final center = tester.getCenter(find.byType(EditorZoomSurface));
      final scaleEvent = PointerScaleEvent(
        position: center,
        scale: math.exp(0.5),
      );
      tester.binding.handlePointerEvent(scaleEvent);
      await tester.pump();

      expect(receivedFactors, hasLength(1));
      expect(receivedFactors.single, closeTo(kEditorWheelZoomBase, 1e-3));
    });
  });

  group('Touch target sizing & tablet layout', () {
    testWidgets(
      'LiveSceneClipLauncherGrid M/S/R toggles meet touch-friendly size',
      (WidgetTester tester) async {
        _setViewport(tester, const Size(1440.0, 900.0));
        final controller = _openController(_kDrumAndBassSong);
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: LiveSceneClipLauncherGrid(
                controller: controller,
                studioTheme: controller.themeManager.theme,
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);

        for (final prefix in const <String>[
          'live_strip_mute_',
          'live_strip_solo_',
          'live_strip_arm_',
        ]) {
          final size = tester.getSize(find.byKey(Key('${prefix}kick')));
          expect(
            size.width,
            greaterThanOrEqualTo(_kMinLiveToggleWidth),
            reason: '${prefix}kick width was ${size.width}',
          );
          expect(
            size.height,
            greaterThanOrEqualTo(_kMinLiveToggleHeight),
            reason: '${prefix}kick height was ${size.height}',
          );
        }
      },
    );

    testWidgets(
      'Phone Live Pads thumb mixer labels (>=32px tall) and faders (>=36px wide)',
      (WidgetTester tester) async {
        _setViewport(tester, const Size(390.0, 844.0));
        final controller = _openController(_kDrumAndBassSong);
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: MobilePadPerformanceView(
                controller: controller,
                onPadTriggered: (int _, int _, double _) {},
                onOpenDeviceDrawer: () {},
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);

        for (final trackId in const <String>['kick', 'snare', 'hat', 'sub']) {
          final labelSize = tester.getSize(
            find.byKey(Key('mobile_thumb_label_badge_$trackId')),
          );
          expect(
            labelSize.height,
            greaterThanOrEqualTo(_kMinThumbLabelHeight),
            reason: '$trackId thumb label height was ${labelSize.height}',
          );
          final faderSize = tester.getSize(
            find.byKey(Key('mobile_thumb_fader_$trackId')),
          );
          expect(
            faderSize.width,
            greaterThanOrEqualTo(_kMinThumbFaderTouchWidth),
            reason: '$trackId thumb fader touch width was ${faderSize.width}',
          );
        }
      },
    );

    testWidgets(
      'Tablet 1024x768 loop brace stays clipped within viewport and collapses secondary toolbar items',
      (WidgetTester tester) async {
        _setViewport(tester, const Size(1024.0, 768.0));
        final controller = _openController(_kDrumAndBassSong);
        controller.setLoopRegion(0.0, 64.0);
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: CenterArrangementTimeline(
                controller: controller,
                studioTheme: controller.themeManager.theme,
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);

        final bandRect = tester.getRect(
          find.byKey(const Key('timeline_loop_brace_band')),
        );
        final bodyRect = tester.getRect(
          find.byKey(const Key('timeline_loop_brace_body')),
        );
        final leftRect = tester.getRect(
          find.byKey(const Key('timeline_loop_brace_handle_left')),
        );
        final rightRect = tester.getRect(
          find.byKey(const Key('timeline_loop_brace_handle_right')),
        );
        expect(bodyRect.left, greaterThanOrEqualTo(bandRect.left - 0.1));
        expect(bodyRect.right, lessThanOrEqualTo(bandRect.right + 0.1));
        expect(leftRect.right, lessThanOrEqualTo(bandRect.right + 0.1));
        expect(rightRect.right, lessThanOrEqualTo(bandRect.right + 0.1));

        // Secondary icons collapse into overflow menu at 1024px.
        expect(find.byKey(const Key('timeline_warp_tool_btn')), findsNothing);
        expect(
          find.byKey(const Key('timeline_take_lanes_toggle_btn')),
          findsNothing,
        );
        expect(
          find.byKey(const Key('timeline_curve_shape_pill')),
          findsNothing,
        );
        expect(find.byKey(const Key('timeline_vzoom_fit_btn')), findsNothing);

        await tester.tap(find.byKey(const Key('timeline_tools_overflow_menu')));
        await tester.pumpAndSettle();
        await tester.tap(find.byKey(const Key('timeline_warp_overflow_item')));
        await tester.pumpAndSettle();
        expect(controller.activeEditTool, equals('warp'));
      },
    );
  });

  group('Drum Matrix zoom controls, fills.tona, and clean sample spawn', () {
    test(
      'applyStdlibDrumFillToSource handles blank, insert, replace, and kit',
      () {
        final fromBlank = applyStdlibDrumFillToSource(
          _kBlankSongScript,
          voiceId: 'snare',
          fillName: 'fill_snare',
        );
        expect(fromBlank, contains('snare = Drum(#snare)'));
        expect(fromBlank, contains('#main 1bar {'));
        expect(fromBlank, contains('    snare fill_snare'));

        final replaced = applyStdlibDrumFillToSource(
          _kDrumAndBassSong,
          voiceId: 'snare',
          fillName: 'roll16',
          sectionName: 'drop',
          voiceAlreadyDeclared: true,
        );
        expect(replaced, contains('    snare roll16'));
        expect('snare = Drum(#snare)'.allMatches(replaced).length, equals(1));

        const kitSong =
            'bpm: 126\nkit: #house\n#main 4bars {\n    kick [X _ _ _]\n}\n';
        final withKit = applyStdlibDrumFillToSource(
          kitSong,
          voiceId: 'snare',
          fillName: 'fill_break',
          sectionName: 'main',
        );
        expect(withKit, isNot(contains('snare = Drum(#snare)')));
        expect(withKit, contains('    snare fill_break'));

        expect(
          applyStdlibDrumFillToSource(
            _kBlankSongScript,
            voiceId: 'bad voice!',
            fillName: 'fill_snare',
          ),
          equals(_kBlankSongScript),
        );
      },
    );

    testWidgets(
      'Drum Matrix zoom -/+/Fit buttons zoom horizontally and Fill picker inserts valid fills.tona',
      (WidgetTester tester) async {
        _setViewport(tester, const Size(1280.0, 720.0));
        final controller = _openController(_kDrumAndBassSong);
        final stdlibPatterns = controller.stdlibCatalog
            .where((StdlibCatalogEntry e) => e.kind == StdlibEntryKind.pattern)
            .toList(growable: false);
        expect(stdlibPatterns, isNotEmpty);

        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: SizedBox(
                width: 1100.0,
                height: 320.0,
                child: DrumMatrixTouchStudio(controller: controller),
              ),
            ),
          ),
        );
        await tester.pumpAndSettle();

        expect(
          find.byKey(const Key('drum_matrix_horizontal_scroll')),
          findsNothing,
        );
        await tester.tap(find.byKey(const Key('drum_matrix_zoom_in_btn')));
        await tester.pumpAndSettle();
        expect(
          find.byKey(const Key('drum_matrix_horizontal_scroll')),
          findsOneWidget,
        );
        await tester.tap(find.byKey(const Key('drum_matrix_zoom_out_btn')));
        await tester.pumpAndSettle();
        expect(
          find.byKey(const Key('drum_matrix_horizontal_scroll')),
          findsNothing,
        );

        await tester.tap(find.byKey(const Key('drum_matrix_zoom_in_btn')));
        await tester.tap(find.byKey(const Key('drum_matrix_zoom_in_btn')));
        await tester.pumpAndSettle();
        expect(
          find.byKey(const Key('drum_matrix_horizontal_scroll')),
          findsOneWidget,
        );
        await tester.tap(find.byKey(const Key('drum_matrix_zoom_fit_btn')));
        await tester.pumpAndSettle();
        expect(
          find.byKey(const Key('drum_matrix_horizontal_scroll')),
          findsNothing,
        );

        final firstPattern = stdlibPatterns.first.name;
        await tester.tap(find.byKey(const Key('drum_matrix_fill_picker_btn')));
        await tester.pumpAndSettle();
        await tester.tap(
          find.byKey(Key('drum_matrix_fill_item_$firstPattern')),
        );
        await tester.pumpAndSettle();

        expect(controller.sourceCode, contains(firstPattern));
        expect(
          controller.lens.diagnostics.where(
            (TonaDiagnostic d) => d.severity.toLowerCase() == 'error',
          ),
          isEmpty,
        );
      },
    );

    test(
      'SampleChopLens.extractFromScript yields honest rest steps when no pattern line exists',
      () {
        const script = 'bpm: 120\nbrk = Sample("drum_break_120bpm.wav")\n';
        final chops = SampleChopLens.extractFromScript(script);
        expect(chops, hasLength(1));
        expect(chops.single.steps, hasLength(16));
        expect(
          chops.single.steps.every((SampleChopStep s) => s.isRest),
          isTrue,
        );
      },
    );

    testWidgets(
      'LeftCollapsibleBrowser spawns clean empty Sample() track without demo slices',
      (WidgetTester tester) async {
        _setViewport(tester, const Size(1280.0, 800.0));
        final controller = _openController(_kBlankSongScript);
        await tester.pumpWidget(
          MaterialApp(
            home: Scaffold(
              body: LeftCollapsibleBrowser(controller: controller),
            ),
          ),
        );
        await tester.pumpAndSettle();

        await tester.tap(find.byKey(LeftCollapsibleBrowserKeys.tabSamples));
        await tester.pumpAndSettle();

        final firstAddSampleBtn =
            find.byWidgetPredicate((Widget w) {
              final key = w.key;
              return key is ValueKey<String> &&
                  key.value.startsWith('browser_add_button_');
            }).first;
        await tester.tap(firstAddSampleBtn);
        await tester.pumpAndSettle();

        expect(controller.sourceCode, contains('Sample("'));
        expect(controller.sourceCode, isNot(contains('15.rev')));
        expect(controller.sourceCode, isNot(contains('[0 1 2 3')));
        expect(
          controller.lens.diagnostics.where(
            (TonaDiagnostic d) => d.severity.toLowerCase() == 'error',
          ),
          isEmpty,
        );

        // Switching to Presets exposes stdlib fills.tona under Patterns & Fills.
        await tester.tap(find.byKey(LeftCollapsibleBrowserKeys.tabPresets));
        await tester.pumpAndSettle();
        final fillsCategoryPill = find.byKey(
          const Key(
            'browser_category_pill_${BrowserCategories.patternsAndFills}',
          ),
        );
        expect(fillsCategoryPill, findsOneWidget);
        await tester.ensureVisible(fillsCategoryPill);
        await tester.tap(fillsCategoryPill);
        await tester.pumpAndSettle();
        final firstFillAddBtn =
            find.byWidgetPredicate((Widget w) {
              final key = w.key;
              return key is ValueKey<String> &&
                  key.value.startsWith('browser_add_button_stdlib_');
            }).first;
        await tester.tap(firstFillAddBtn);
        await tester.pumpAndSettle();
        expect(controller.sourceCode, contains('snare '));
        expect(
          controller.lens.diagnostics.where(
            (TonaDiagnostic d) => d.severity.toLowerCase() == 'error',
          ),
          isEmpty,
        );
      },
    );

    test(
      'End-to-end blank song to multi-track tune compiles cleanly via native FFI',
      () {
        final controller = _openController(_kBlankSongScript);

        final stdlibInst = controller.stdlibCatalog.firstWhere(
          (StdlibCatalogEntry e) => e.kind == StdlibEntryKind.instrument,
        );
        final stdlibKit = controller.stdlibCatalog.firstWhere(
          (StdlibCatalogEntry e) => e.kind == StdlibEntryKind.kit,
        );
        final stdlibPattern = controller.stdlibCatalog.firstWhere(
          (StdlibCatalogEntry e) => e.kind == StdlibEntryKind.pattern,
        );
        final sampleFile = controller.allAvailableSamples.first.fileName;

        // 1. Add stdlib kit + stdlib instrument + clean sample (empty lane).
        controller.loadScript(
          applyStdlibKitToSource(controller.sourceCode, stdlibKit.name),
        );
        controller.spawnInstrument(
          varName: 'lead_voice',
          moduleType: stdlibInst.name,
        );
        controller.spawnInstrument(
          varName: 'tex_sample',
          moduleType: 'Sample("$sampleFile")',
        );
        expect(controller.sourceCode, isNot(contains('15.rev')));
        expect(controller.sourceCode, contains('Sample("$sampleFile")'));

        // 2. Insert a drum fill snippet from stdlib patterns/fills.tona.
        controller.loadScript(
          applyStdlibDrumFillToSource(
            controller.sourceCode,
            voiceId: 'snare',
            fillName: stdlibPattern.name,
          ),
        );

        // 3. Author musical notes + kick groove + FX send cleanly.
        final tune =
            '${controller.sourceCode.trimRight()}\n'
            '#groove 4bars {\n'
            '    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n'
            '    snare ${stdlibPattern.name}\n'
            '    lead_voice [C4:4 _ Eb4:2 G4:2]\n'
            '}\n'
            'song {\n'
            '    #groove\n'
            '}\n';
        controller.loadScript(tune);
        controller.insertEffect(
          instrumentId: 'lead_voice',
          effectModule: 'Reverb',
        );

        final errors = controller.lens.diagnostics
            .where((TonaDiagnostic d) => d.severity.toLowerCase() == 'error')
            .toList(growable: false);
        expect(
          errors,
          isEmpty,
          reason: 'Errors: $errors\n${controller.sourceCode}',
        );
        expect(
          controller.lens.instruments.any(
            (InstrumentRoutingLens i) => i.instrumentId == 'lead_voice',
          ),
          isTrue,
        );
        expect(
          controller.lens.instruments.any(
            (InstrumentRoutingLens i) => i.instrumentId == 'tex_sample',
          ),
          isTrue,
        );
        expect(controller.lens.sections, isNotEmpty);
        expect(controller.lens.melodicSequences, isNotEmpty);
      },
    );
  });
}
