import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';

import 'test_font_loader.dart';
import 'test_starter_fixtures.dart';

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

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  testWidgets(
    'TonaLiveStudioApp verifies AST value scrubbing, Piano Roll transpose/velocity, Drum Matrix, and Module Library',
    (WidgetTester tester) async {
      tester.view.physicalSize = const Size(1600, 1000);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(() {
        tester.view.resetPhysicalSize();
        tester.view.resetDevicePixelRatio();
      });

      final controller = TonaStudioController(
        bridge: TonaRustBridge.open(),
        webAudioDriver: _SilentWebAudioDriver(),
        initialScript: kCompactSixTrackGrooveScript,
        initialIsPlaying: false,
      );
      addTearDown(controller.dispose);
      await controller.initialize(
        startTelemetryLoop: false,
        restoreFromDisk: false,
      );

      await tester.pumpWidget(
        TonaLiveStudioApp(controller: controller, initialShowCodeEditor: true),
      );
      await tester.pumpAndSettle();

      // 1. Verify In-Code Value Touch Scrubbing & #tag Pill Selection in TonaLiveStudioApp
      expect(find.byKey(AppConstants.codeEditorTextFieldKey), findsOneWidget);
      expect(find.byKey(AppConstants.inCodeValueRibbonKey), findsOneWidget);
      expect(find.byKey(AppConstants.pianoRollCanvasKey), findsOneWidget);

      final initialRevision = controller.revision;
      final bpmLensIdx = controller.lens.inCodeValues.indexWhere(
        (InCodeValueLens v) => v.paramName == 'bpm',
      );
      expect(bpmLensIdx, greaterThanOrEqualTo(0));
      await tester.tap(find.byKey(Key('scrub_plus_global_bpm_$bpmLensIdx')));
      await tester.pumpAndSettle();
      expect(controller.revision, greaterThan(initialRevision));
      expect(controller.lens.bpm, greaterThan(128.0));

      final waveformLens = controller.lens.inCodeValues.firstWhere(
        (InCodeValueLens v) =>
            v.kind == InCodeTokenKind.symbolTag &&
            v.paramName == 'waveform' &&
            (v.allowedTags.contains('#pulse') ||
                v.allowedTags.contains('pulse') ||
                v.allowedTags.contains('#triangle')),
      );
      controller.selectInCodeTag(waveformLens, 'pulse');
      await tester.pumpAndSettle();
      expect(controller.sourceCode, contains('#pulse'));

      // 2. Piano Roll transpose & velocity stalk editing
      final preTransposeCode = controller.sourceCode;
      if (find
          .byKey(const Key('piano_roll_transpose_up_btn'))
          .evaluate()
          .isEmpty) {
        await tester.tap(
          find.byKey(const Key('piano_roll_tools_drawer_toggle_btn')),
        );
        await tester.pumpAndSettle();
      }
      await tester.tap(find.byKey(const Key('piano_roll_transpose_up_btn')));
      await tester.pump(const Duration(milliseconds: 350));
      await tester.pumpAndSettle();
      expect(controller.sourceCode, isNot(equals(preTransposeCode)));
      expect(
        controller.lens.diagnostics.where((d) => d.severity == 'error'),
        isEmpty,
      );

      final activeSeqIdx = controller.selectedMelodicSequenceIndex;
      final stalkFinder = find.byKey(Key('velocity_stalk_${activeSeqIdx}_0'));
      for (int i = 0; i < 2 && stalkFinder.evaluate().isEmpty; i++) {
        await tester.tap(
          find.byKey(const Key('piano_roll_velocity_drawer_toggle_btn')),
        );
        await tester.pumpAndSettle();
      }
      expect(stalkFinder, findsOneWidget);
      await tester.tap(stalkFinder);
      await tester.pump(const Duration(milliseconds: 350));
      await tester.pumpAndSettle();
      expect(controller.sourceCode, contains('@'));

      // 3. Drum Matrix Euclidean generator
      await tester.tap(find.byKey(const Key('workbench_tab_drum_matrix')));
      await tester.pump(const Duration(milliseconds: 350));
      await tester.pumpAndSettle();
      expect(find.byType(DrumMatrixTouchStudio), findsOneWidget);

      await tester.tap(find.byKey(const Key('drum_convert_mode_0')));
      await tester.pump(const Duration(milliseconds: 350));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('drum_euclid_plus_0')));
      await tester.pump(const Duration(milliseconds: 350));
      await tester.pumpAndSettle();
      expect(
        controller.lens.diagnostics.where((d) => d.severity == 'error'),
        isEmpty,
      );

      // 4. Module Library search and insertion (via bottom_detail_more_menu)
      await tester.tap(find.byKey(const Key('bottom_detail_more_menu')));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('workbench_tab_module_library')));
      await tester.pumpAndSettle();
      expect(find.byType(ModuleLibraryBrowserPanel), findsOneWidget);
      expect(find.byKey(AppConstants.moduleSearchFieldKey), findsOneWidget);
    },
  );
}
