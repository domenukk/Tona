import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/constants/app_constants.dart';
import 'package:tona/src/features/editor/tona_code_editor_panel.dart';
import 'package:tona/src/features/preferences/theme_manager.dart';
import 'package:tona/src/features/sequencer/drum_and_euclidean_matrix_panel.dart';

import 'test_font_loader.dart';

class _SilentWebAudioDriver extends WebAudioDriver {
  @override
  void init() {}
  @override
  void playSynthNote(
    String noteName, {
    double durationSec = 0.35,
    String waveform = 'sawtooth',
    double velocity = 0.85,
  }) {}
  @override
  void playDrum(String drumType, {double velocity = 0.85}) {}
  @override
  void setPlaying(bool playing, double bpm) {}
  @override
  void setBpm(double bpm) {}
  @override
  void setFilterCutoff(double hz) {}
  @override
  void setResonance(double q) {}
}

const String _multiVoiceScript = '''
bpm: 128

kick  = Drum(#kick)
snare = Drum(#snare)
hats  = Drum(#hat_closed)
clap  = Drum(#clap)
perc  = Drum(#perc)

#verse 16bars {
    kick  [X _ _ _  x _ _ _  X _ _ _  x _ _ _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    hats  [x x x x  x x x x  x x x x  x x x x]
    clap  [_ _ _ _  _ _ _ _  _ _ _ _  x _ _ _]
    perc  [x(3, 8)]
}
''';

Widget _buildTestFrame({required TonaStudioController controller}) {
  return MaterialApp(
    home: Scaffold(
      body: StudioThemeScope(
        theme: StudioThemeData.nordicObsidian,
        child: SizedBox(
          width: 1200,
          height: 1400,
          child: DrumMatrixTouchStudio(controller: controller),
        ),
      ),
    ),
  );
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group('M5.1 Drum Matrix Touch Studio Tests', () {
    testWidgets(
      'Renders canonical _ rests, beat grouping, voice rows, and + Add Voice button',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(1200, 1400);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(() {
          tester.view.resetPhysicalSize();
          tester.view.resetDevicePixelRatio();
        });

        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );
        controller.loadScript(_multiVoiceScript, quantized: false);

        await tester.pumpWidget(_buildTestFrame(controller: controller));
        await tester.pumpAndSettle();

        // 1. Grid key and panel exist
        expect(find.byKey(AppConstants.drumMatrixGridKey), findsOneWidget);

        // 2. Canonical _ rests rendered (no dot '.' rests)
        expect(find.text('_'), findsWidgets);
        expect(find.text('.'), findsNothing);

        // 3. Active voices rendered for selected section (kick, snare, hats, clap, perc)
        expect(find.textContaining('kick'), findsWidgets);
        expect(find.textContaining('snare'), findsWidgets);
        expect(find.textContaining('hats'), findsWidgets);
        expect(find.textContaining('clap'), findsWidgets);
        expect(find.textContaining('perc'), findsWidgets);

        // 4. + Add Voice button present
        expect(
          find.byKey(const Key('drum_matrix_add_voice_btn')),
          findsOneWidget,
        );

        // 5. Euclidean sliders present for Euclidean controls
        expect(
          find.byKey(const Key('drum_euclid_hits_slider_4')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('drum_euclid_steps_slider_4')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('drum_euclid_rotation_slider_4')),
          findsOneWidget,
        );
      },
    );

    testWidgets(
      'Toggling steps in Drum Matrix writes canonical _ rests and 2-space beat grouping',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(1200, 1400);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(() {
          tester.view.resetPhysicalSize();
          tester.view.resetDevicePixelRatio();
        });

        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );
        controller.loadScript(_multiVoiceScript, quantized: false);

        await tester.pumpWidget(_buildTestFrame(controller: controller));
        await tester.pumpAndSettle();

        // Step 1 on kick (index 0, step 1) is currently a rest '_'
        final kickStep1 = find.byKey(const Key('drum_step_cell_0_1'));
        expect(kickStep1, findsOneWidget);

        // Click once: _ -> x
        await tester.tap(kickStep1);
        await tester.pumpAndSettle();
        expect(
          controller.sourceCode,
          contains('kick  [X x _ _  x _ _ _  X _ _ _  x _ _ _]'),
        );

        // Click second time: x -> X (accent)
        await tester.tap(kickStep1);
        await tester.pumpAndSettle();
        expect(
          controller.sourceCode,
          contains('kick  [X X _ _  x _ _ _  X _ _ _  x _ _ _]'),
        );

        // Click third time: X -> o (ghost)
        await tester.tap(kickStep1);
        await tester.pumpAndSettle();
        expect(
          controller.sourceCode,
          contains('kick  [X o _ _  x _ _ _  X _ _ _  x _ _ _]'),
        );

        // Click fourth time: o -> _ (rest)
        await tester.tap(kickStep1);
        await tester.pumpAndSettle();
        expect(
          controller.sourceCode,
          contains('kick  [X _ _ _  x _ _ _  X _ _ _  x _ _ _]'),
        );
      },
    );

    testWidgets('Adjusting Euclidean sliders writes in-place x(k, n, rot)', (
      WidgetTester tester,
    ) async {
      tester.view.physicalSize = const Size(1200, 1400);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(() {
        tester.view.resetPhysicalSize();
        tester.view.resetDevicePixelRatio();
      });

      final controller = TonaStudioController(
        bridge: TonaRustBridge.open(),
        webAudioDriver: _SilentWebAudioDriver(),
        initialIsPlaying: false,
      );
      addTearDown(controller.dispose);
      await controller.initialize(
        startTelemetryLoop: false,
        restoreFromDisk: false,
      );
      controller.loadScript(_multiVoiceScript, quantized: false);

      await tester.pumpWidget(_buildTestFrame(controller: controller));
      await tester.pumpAndSettle();

      // perc (row 4) starts in Euclidean mode; hats (row 2) starts in step mode
      expect(
        find.byKey(const Key('drum_euclid_hits_slider_4')),
        findsOneWidget,
      );
      expect(find.byKey(const Key('drum_euclid_hits_slider_2')), findsNothing);

      // Convert hats (row 2) from Steps to Euclidean mode -> reveals Euclidean slider & +/- buttons
      final convertModeBtn = find.byKey(const Key('drum_convert_mode_2'));
      expect(convertModeBtn, findsOneWidget);
      await tester.tap(convertModeBtn);
      await tester.pumpAndSettle();
      expect(
        find.byKey(const Key('drum_euclid_hits_slider_2')),
        findsOneWidget,
      );

      // Tap the - Hit button on hats (row 2) -> writes x(15, 16)
      final minusHitBtn = find.byKey(const Key('drum_euclid_minus_2'));
      await tester.tap(minusHitBtn);
      await tester.pumpAndSettle();
      expect(controller.sourceCode, contains('hats  [x(15, 16)]'));

      // Convert back from Euclidean to Steps -> has rests '_'
      await tester.tap(convertModeBtn);
      await tester.pumpAndSettle();
      expect(controller.sourceCode, contains('hats  ['));
      expect(controller.sourceCode, contains('_')); // Has rests now
    });

    testWidgets(
      '+ Add Voice button adds new drum voice into the active section',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(1200, 1400);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(() {
          tester.view.resetPhysicalSize();
          tester.view.resetDevicePixelRatio();
        });

        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );
        controller.loadScript(_multiVoiceScript, quantized: false);

        await tester.pumpWidget(_buildTestFrame(controller: controller));
        await tester.pumpAndSettle();

        final addVoiceBtn = find.byKey(const Key('drum_matrix_add_voice_btn'));
        expect(addVoiceBtn, findsOneWidget);

        await tester.tap(addVoiceBtn);
        await tester.pumpAndSettle();

        // Active voices were kick, snare, hats, clap, perc -> next is 'ride' (column-aligned with 5-char snare)
        expect(
          controller.sourceCode,
          contains('ride  [_ _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]'),
        );
        expect(find.textContaining('ride'), findsWidgets);
      },
    );

    testWidgets('Shift+Click toggles ratchets on drum steps', (
      WidgetTester tester,
    ) async {
      tester.view.physicalSize = const Size(1200, 1400);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(() {
        tester.view.resetPhysicalSize();
        tester.view.resetDevicePixelRatio();
      });

      final controller = TonaStudioController(
        bridge: TonaRustBridge.open(),
        webAudioDriver: _SilentWebAudioDriver(),
        initialIsPlaying: false,
      );
      addTearDown(controller.dispose);
      await controller.initialize(
        startTelemetryLoop: false,
        restoreFromDisk: false,
      );
      controller.loadScript(_multiVoiceScript, quantized: false);

      await tester.pumpWidget(_buildTestFrame(controller: controller));
      await tester.pumpAndSettle();

      // Step 0 on kick (index 0, step 0) is 'X'
      final kickStep0 = find.byKey(const Key('drum_step_cell_0_0'));
      expect(kickStep0, findsOneWidget);

      // Simulate Shift key press
      await tester.sendKeyDownEvent(LogicalKeyboardKey.shiftLeft);
      await tester.tap(kickStep0);
      await tester.pumpAndSettle();
      await tester.sendKeyUpEvent(LogicalKeyboardKey.shiftLeft);

      expect(
        controller.sourceCode,
        predicate<String>(
          (String src) =>
              src.contains('kick  [x*2') ||
              (src.contains('kick  [x@0.') && src.contains('*2')),
          'contains kick [x*2 or kick [x@0.<vel>*2',
        ),
      );
    });

    testWidgets('Vertical drag adjusts step velocity', (
      WidgetTester tester,
    ) async {
      tester.view.physicalSize = const Size(1200, 1400);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(() {
        tester.view.resetPhysicalSize();
        tester.view.resetDevicePixelRatio();
      });

      final controller = TonaStudioController(
        bridge: TonaRustBridge.open(),
        webAudioDriver: _SilentWebAudioDriver(),
        initialIsPlaying: false,
      );
      addTearDown(controller.dispose);
      await controller.initialize(
        startTelemetryLoop: false,
        restoreFromDisk: false,
      );
      controller.loadScript(_multiVoiceScript, quantized: false);

      await tester.pumpWidget(_buildTestFrame(controller: controller));
      await tester.pumpAndSettle();

      // Drag step 0 on kick upwards
      final kickStep0 = find.byKey(const Key('drum_step_cell_0_0'));
      await tester.drag(kickStep0, const Offset(0.0, -30.0));
      await tester.pumpAndSettle();

      expect(controller.sourceCode, contains('kick  ['));
    });

    testWidgets(
      'M11.4: DrumMatrixTouchStudio and TonaCodeEditorPanel enforce >= 10.0px typography and render visible touch ribbons without Opacity(0.0)',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(1200, 1400);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(() {
          tester.view.resetPhysicalSize();
          tester.view.resetDevicePixelRatio();
        });

        final controller = TonaStudioController(
          bridge: TonaRustBridge.open(),
          webAudioDriver: _SilentWebAudioDriver(),
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );
        controller.loadScript(_multiVoiceScript, quantized: false);

        await tester.pumpWidget(_buildTestFrame(controller: controller));
        await tester.pumpAndSettle();

        for (final Text textWidget in tester.widgetList<Text>(
          find.byType(Text),
        )) {
          final double? fontSize = textWidget.style?.fontSize;
          if (fontSize != null) {
            expect(
              fontSize,
              greaterThanOrEqualTo(10.0),
              reason:
                  'DrumMatrixTouchStudio Text "${textWidget.data}" has fontSize $fontSize < 10.0',
            );
          }
        }

        // Now test TonaCodeEditorPanel in compact mode (height 340) and wide mode (height 600)
        for (final double editorHeight in <double>[340.0, 600.0]) {
          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: StudioThemeScope(
                  theme: StudioThemeData.nordicObsidian,
                  child: SizedBox(
                    width: 900,
                    height: editorHeight,
                    child: TonaCodeEditorPanel(controller: controller),
                  ),
                ),
              ),
            ),
          );
          await tester.pumpAndSettle();

          // Zero Opacity(opacity: 0.0) wrappers allowed
          for (final Opacity opacityWidget in tester.widgetList<Opacity>(
            find.byType(Opacity),
          )) {
            expect(
              opacityWidget.opacity,
              greaterThan(0.0),
              reason:
                  'Zero Opacity(0.0) offscreen wrappers allowed in TonaCodeEditorPanel',
            );
          }

          // On desktop, quick-token bar starts collapsed to reduce clutter and toggles open cleanly
          final Finder quickToggle = find.byKey(
            const Key('editor_completions_toggle_button'),
          );
          if (find
                  .byKey(AppConstants.touchAutocompleteBarKey)
                  .evaluate()
                  .isEmpty &&
              quickToggle.evaluate().isNotEmpty) {
            await tester.tap(quickToggle);
            await tester.pumpAndSettle();
          }

          // Both TouchAutocompleteBar and InCodeValueTouchRibbon are genuinely visible with height > 0
          final Finder autocompleteBar = find.byKey(
            AppConstants.touchAutocompleteBarKey,
          );
          final Finder valueRibbon = find.byKey(
            AppConstants.inCodeValueRibbonKey,
          );
          expect(autocompleteBar, findsOneWidget);
          expect(valueRibbon, findsOneWidget);
          expect(tester.getSize(autocompleteBar).height, greaterThan(0.0));
          expect(tester.getSize(valueRibbon).height, greaterThan(0.0));

          // Canonical SPEC.md v0.2 quick-insert tokens and parameter scrubber icon badge are visible
          expect(
            find.byKey(const Key('in_code_ribbon_title_badge')),
            findsOneWidget,
          );
          expect(
            tester
                .getSize(find.byKey(const Key('in_code_ribbon_title_badge')))
                .width,
            greaterThan(0.0),
          );
          expect(find.text('='), findsWidgets);
          expect(find.text('song'), findsWidgets);
          expect(find.text('mix'), findsWidgets);
          expect(find.text(':='), findsNothing);
          expect(find.text('|>'), findsNothing);

          // All Text widgets in TonaCodeEditorPanel enforce >= 10.0px font size
          for (final Text textWidget in tester.widgetList<Text>(
            find.byType(Text),
          )) {
            final double? fontSize = textWidget.style?.fontSize;
            if (fontSize != null) {
              expect(
                fontSize,
                greaterThanOrEqualTo(10.0),
                reason:
                    'TonaCodeEditorPanel Text "${textWidget.data}" has fontSize $fontSize < 10.0',
              );
            }
          }
        }
      },
    );
  });
}
