import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/constants/app_constants.dart';
import 'package:tona/src/features/editor/in_code_scrubber.dart';
import 'package:tona/src/features/editor/tona_code_editor_panel.dart';
import 'package:tona/src/features/studio/live_studio_app_shell.dart';

import 'test_font_loader.dart';

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group(
    'M20.2: Always-Visible Inline Sliders for macro Declarations & 0..1 Normalized Amounts',
    () {
      testWidgets(
        '1. InCodeScrubberWidget renders fixed 44px inline pill slider and 34px tabular value badge with 0px jitter for macro and 0..1 normalized spans',
        (WidgetTester tester) async {
          final liveUpdates = <double>[];
          final committedUpdates = <double>[];
          int scrubEnds = 0;

          Widget buildScrubber(
            double rawVal, {
            bool isMacro = true,
            TonaNumberUnit unit = TonaNumberUnit.normalized,
          }) {
            return MaterialApp(
              home: Scaffold(
                body: Center(
                  child: InCodeScrubberWidget(
                    tokenSpan: InCodeTokenSpan(
                      lineIndex: 4,
                      startChar: 16,
                      endChar: 20,
                      rawValue: rawVal,
                      unit: unit,
                      targetParamName: 'squelch',
                      isMacro: isMacro,
                    ),
                    defaultValue: 0.55,
                    onLiveValueChanged: liveUpdates.add,
                    onValueChanged: committedUpdates.add,
                    onScrubEnd: () => scrubEnds++,
                  ),
                ),
              ),
            );
          }

          await tester.pumpWidget(buildScrubber(0.10));
          await tester.pump();

          final inlineSliderFinder = find.byKey(
            const Key('in_code_scrubber_inline_slider_squelch_4'),
          );
          final valueBadgeFinder = find.byKey(
            const Key('in_code_scrubber_value_badge_squelch_4'),
          );
          expect(inlineSliderFinder, findsOneWidget);
          expect(valueBadgeFinder, findsOneWidget);

          final sliderSizeAt010 = tester.getSize(inlineSliderFinder);
          final badgeSizeAt010 = tester.getSize(valueBadgeFinder);
          expect(sliderSizeAt010.width, equals(44.0));
          expect(sliderSizeAt010.height, equals(8.0));
          expect(badgeSizeAt010.width, equals(34.0));

          // Update to 0.95 and verify 0.0px readout width jitter
          await tester.pumpWidget(buildScrubber(0.95));
          await tester.pump();
          final badgeSizeAt095 = tester.getSize(valueBadgeFinder);
          expect(badgeSizeAt095.width, equals(34.0));
          expect(
            (badgeSizeAt095.width - badgeSizeAt010.width).abs(),
            equals(0.0),
          );

          // Verify tabularFigures() is set on value Text
          final valueText = tester.widget<Text>(find.text('0.95'));
          expect(
            valueText.style?.fontFeatures,
            contains(const FontFeature.tabularFigures()),
          );

          // Drag horizontally and verify live updates + drag-end commit
          await tester.pumpWidget(buildScrubber(0.50));
          await tester.pump();
          liveUpdates.clear();
          committedUpdates.clear();

          final scrubberFinder = find.byKey(
            const Key('in_code_scrubber_squelch_4'),
          );
          await tester.drag(scrubberFinder, const Offset(60.0, 0.0));
          await tester.pump();

          expect(liveUpdates, isNotEmpty);
          expect(liveUpdates.last, greaterThan(0.50));
          expect(committedUpdates, isNotEmpty);
          expect(committedUpdates.last, closeTo(liveUpdates.last, 1e-6));
          expect(scrubEnds, greaterThanOrEqualTo(1));

          // Double-tap resets to defaultValue (0.55)
          await tester.tap(scrubberFinder);
          await tester.pump(const Duration(milliseconds: 50));
          await tester.tap(scrubberFinder);
          await tester.pump(const Duration(milliseconds: 350));
          expect(committedUpdates.last, closeTo(0.55, 1e-6));

          // Non-macro Hz parameter does not show inline pill slider
          await tester.pumpWidget(
            buildScrubber(1200.0, isMacro: false, unit: TonaNumberUnit.hz),
          );
          await tester.pump();
          expect(inlineSliderFinder, findsNothing);
        },
      );

      testWidgets(
        '2. Mounted TonaLiveStudioApp surfaces macro squelch inline slider in InCodeValueTouchRibbon and syncs drag & double-tap reset to .tona SSOT',
        (WidgetTester tester) async {
          tester.view.physicalSize = const Size(1600, 900);
          tester.view.devicePixelRatio = 1.0;
          addTearDown(() {
            tester.view.resetPhysicalSize();
            tester.view.resetDevicePixelRatio();
          });

          final tempDir = Directory.systemTemp.createTempSync('tona_m20_2_');
          addTearDown(() {
            if (tempDir.existsSync()) {
              tempDir.deleteSync(recursive: true);
            }
          });

          const scriptWithMacro = '''
bpm: 128
root: C2
scale: #minor

sub = PolySynth(waveform: #saw, cutoff: 240hz, res: 0.25)
macro squelch = 0.55 { sub.cutoff: 120hz..2400hz }

#intro 4bars {
    sub [C2 _ C2 _ Eb2 _ G2 _]
}
''';

          final bridge = TonaRustBridge.open(storageDirPath: tempDir.path);
          final controller = TonaStudioController(bridge: bridge);
          addTearDown(controller.dispose);
          await controller.initialize(
            startTelemetryLoop: false,
            restoreFromDisk: false,
          );
          controller.loadScript(scriptWithMacro, quantized: false);

          final macroLens =
              controller.lens.inCodeValues
                  .where((v) => v.paramName == 'squelch')
                  .firstOrNull;
          expect(macroLens, isNotNull);
          expect(
            InCodeValueTouchRibbon.isMacroDeclarationValue(macroLens!),
            isTrue,
          );
          expect(
            InCodeValueTouchRibbon.isMacroOrNormalizedValue(macroLens),
            isTrue,
          );

          final resLens =
              controller.lens.inCodeValues
                  .where((v) => v.paramName == 'res')
                  .firstOrNull;
          expect(resLens, isNotNull);
          expect(
            InCodeValueTouchRibbon.isMacroDeclarationValue(resLens!),
            isFalse,
          );
          expect(
            InCodeValueTouchRibbon.isMacroOrNormalizedValue(resLens),
            isTrue,
          );

          await tester.pumpWidget(
            TonaLiveStudioApp(
              controller: controller,
              initialShowCodeEditor: true,
            ),
          );
          await tester.pump();

          // Desktop Code Editor surfaces InCodeValueTouchRibbon live with macro inline sliders
          expect(find.byKey(AppConstants.inCodeValueRibbonKey), findsOneWidget);

          final macroLine = macroLens.span.line;
          final inlineSliderKey = Key(
            'in_code_scrubber_inline_slider_squelch_$macroLine',
          );
          final valueBadgeKey = Key(
            'in_code_scrubber_value_badge_squelch_$macroLine',
          );
          final scrubberKey = Key('in_code_scrubber_squelch_$macroLine');

          expect(find.byKey(inlineSliderKey), findsOneWidget);
          expect(find.byKey(valueBadgeKey), findsOneWidget);
          expect(
            tester.getSize(find.byKey(inlineSliderKey)).width,
            equals(44.0),
          );
          expect(tester.getSize(find.byKey(valueBadgeKey)).width, equals(34.0));

          // Drag macro slider horizontally to increase squelch > 0.55 and verify .tona SSOT updates
          await tester.drag(find.byKey(scrubberKey), const Offset(60.0, 0.0));
          await tester.pump();

          final updatedMacroLens =
              controller.lens.inCodeValues
                  .where((v) => v.paramName == 'squelch')
                  .first;
          expect(updatedMacroLens.numericValue!, greaterThan(0.60));
          expect(
            controller.sourceCode,
            contains(
              'macro squelch = ${updatedMacroLens.numericValue!.toStringAsFixed(2)}',
            ),
          );
          expect(controller.lens.diagnostics.where((d) => d.isError), isEmpty);

          // Double-tap resets squelch back to initial 0.55 in .tona source
          final refreshedScrubberKey = Key(
            'in_code_scrubber_squelch_${updatedMacroLens.span.line}',
          );
          await tester.tap(find.byKey(refreshedScrubberKey));
          await tester.pump(const Duration(milliseconds: 50));
          await tester.tap(find.byKey(refreshedScrubberKey));
          await tester.pump(const Duration(milliseconds: 350));

          expect(controller.sourceCode, contains('macro squelch = 0.55'));
        },
      );
    },
  );
}
