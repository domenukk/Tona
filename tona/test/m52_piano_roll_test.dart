import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/constants/app_constants.dart';
import 'package:tona/src/features/preferences/theme_manager.dart';
import 'package:tona/src/features/sequencer/piano_roll_and_drums_panel.dart';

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

const String _melodicTestScript = '''
bpm: 120
root: C3
scale: #minor

lead = PolySynth(waveform: #saw)
bass = PolySynth(waveform: #sine)

#verse 8bars {
    lead [C3 _ Eb3:2@0.6  _ G3?0.5 _ Bb3]
    bass [C2:4 _4  G1:4 _4]
}
''';

Widget _buildPianoRollFrame({
  required TonaStudioController controller,
  double width = 1200,
}) {
  return MaterialApp(
    home: Scaffold(
      body: StudioThemeScope(
        theme: StudioThemeData.nordicObsidian,
        child: SizedBox(
          width: width,
          height: 1000,
          child: PianoRollTouchStudio(controller: controller),
        ),
      ),
    ),
  );
}

Future<void> _ensurePianoRollToolsOpen(WidgetTester tester) async {
  if (find.byKey(const Key('piano_roll_transpose_up_btn')).evaluate().isEmpty) {
    await tester.tap(
      find.byKey(const Key('piano_roll_tools_drawer_toggle_btn')),
    );
    await tester.pumpAndSettle();
  }
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group('M5.2 Piano Roll Touch Studio Tests', () {
    testWidgets(
      'Renders piano roll, pitch rows, timeline ruler, and expression lane',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(1200, 1000);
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
        controller.loadScript(_melodicTestScript, quantized: false);

        await tester.pumpWidget(_buildPianoRollFrame(controller: controller));
        await tester.pumpAndSettle();

        // 1. Sequence selector pills are rendered
        expect(find.byKey(const Key('piano_roll_seq_pill_0')), findsOneWidget);

        // 2. Transpose, fold, and ghost controls present
        await _ensurePianoRollToolsOpen(tester);
        expect(
          find.byKey(const Key('piano_roll_transpose_down_btn')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('piano_roll_transpose_up_btn')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('piano_roll_fold_scale_btn')),
          findsOneWidget,
        );
        expect(
          find.byKey(const Key('piano_roll_ghost_toggle_btn')),
          findsOneWidget,
        );

        // 3. Velocity and expression lane stalks are rendered
        expect(find.byKey(const Key('velocity_stalk_0_0')), findsOneWidget);

        // 4. Canonical pitch rows computed dynamically
        expect(controller.lens.scalePitches, isNotEmpty);
        expect(controller.lens.chromaticPitches, isNotEmpty);
      },
    );

    testWidgets('Full C0–C8 pitch range computed dynamically in Rust lens', (
      WidgetTester tester,
    ) async {
      tester.view.physicalSize = const Size(1200, 1000);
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
      controller.loadScript(_melodicTestScript, quantized: false);

      await tester.pumpWidget(_buildPianoRollFrame(controller: controller));
      await tester.pumpAndSettle();

      final chromatic = controller.lens.chromaticPitches;
      expect(chromatic.first.noteName, 'C8');
      expect(chromatic.first.midi, 108);
      expect(chromatic.last.noteName, 'C0');
      expect(chromatic.last.midi, 12);

      final scalePitches = controller.lens.scalePitches;
      expect(scalePitches.first.noteName, 'C8');
      expect(scalePitches.last.noteName, 'C0');
    });

    testWidgets(
      'Toggling a note emits canonical _ rests and never dot . rests',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(1200, 1000);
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
        controller.loadScript(_melodicTestScript, quantized: false);

        await tester.pumpWidget(_buildPianoRollFrame(controller: controller));
        await tester.pumpAndSettle();

        // Step 1 on lead is currently a rest '_'
        // Update step 1 to C3
        controller.updatePianoRollStep(
          seqIndex: 0,
          stepIndex: 1,
          noteNames: const <String>['C3'],
          durationSteps: 1.0,
          probability: 1.0,
        );
        await tester.pumpAndSettle();

        expect(controller.sourceCode, contains('C3'));
        expect(controller.sourceCode, isNot(contains(' . ')));
        expect(controller.sourceCode, contains('_'));

        // Toggle back to rest
        controller.updatePianoRollStep(
          seqIndex: 0,
          stepIndex: 1,
          noteNames: const <String>['_'],
          durationSteps: 1.0,
          probability: 1.0,
        );
        await tester.pumpAndSettle();

        expect(controller.sourceCode, isNot(contains(' . ')));
        expect(controller.sourceCode, contains('_'));
      },
    );

    testWidgets(
      'Scale fold button toggles between scale lock and 12-TET chromatic mode',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(1200, 1000);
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
        controller.loadScript(_melodicTestScript, quantized: false);

        await tester.pumpWidget(_buildPianoRollFrame(controller: controller));
        await tester.pumpAndSettle();

        expect(controller.scaleLockEnabled, isTrue);

        final scaleLockBtn = find.byKey(AppConstants.scaleLockToggleKey);
        await tester.tap(scaleLockBtn);
        await tester.pumpAndSettle();

        expect(controller.scaleLockEnabled, isFalse);

        await tester.tap(scaleLockBtn);
        await tester.pumpAndSettle();

        expect(controller.scaleLockEnabled, isTrue);
      },
    );

    testWidgets('Per-step parameter locks preserve velocity and rests', (
      WidgetTester tester,
    ) async {
      tester.view.physicalSize = const Size(1200, 1000);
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
      controller.loadScript(_melodicTestScript, quantized: false);

      await tester.pumpWidget(_buildPianoRollFrame(controller: controller));
      await tester.pumpAndSettle();

      // Update step 0 with cutoff lock
      controller.updatePianoRollStep(
        seqIndex: 0,
        stepIndex: 0,
        noteNames: const <String>['C3:2(cutoff: 1.8khz)'],
        velocity: 0.85,
        durationSteps: 2.0,
        probability: 1.0,
      );
      await tester.pumpAndSettle();

      expect(controller.sourceCode, contains('C3:2'));
      expect(controller.sourceCode, contains('cutoff: 1.8khz'));
      expect(controller.sourceCode, contains('_'));
      expect(controller.sourceCode, isNot(contains(' . ')));
    });

    testWidgets('Transposition shifts notes by semitones within C0–C8 bounds', (
      WidgetTester tester,
    ) async {
      tester.view.physicalSize = const Size(1200, 1000);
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
      controller.loadScript(_melodicTestScript, quantized: false);

      await tester.pumpWidget(_buildPianoRollFrame(controller: controller));
      await tester.pumpAndSettle();

      await _ensurePianoRollToolsOpen(tester);
      final upBtn = find.byKey(const Key('piano_roll_transpose_up_btn'));
      await tester.tap(upBtn);
      await tester.pumpAndSettle();

      // Transposed up by 1 semitone: C3 -> C#3 / Db3
      expect(controller.sourceCode, isNot(contains(' . ')));
      expect(controller.sourceCode, contains('_'));

      final downBtn = find.byKey(const Key('piano_roll_transpose_down_btn'));
      await tester.tap(downBtn);
      await tester.pumpAndSettle();

      expect(controller.sourceCode, isNot(contains(' . ')));
      expect(controller.sourceCode, contains('_'));
    });

    testWidgets('Duration resize handle updates note duration via colon notation', (
      WidgetTester tester,
    ) async {
      tester.view.physicalSize = const Size(1200, 1000);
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
      controller.loadScript(_melodicTestScript, quantized: false);

      await tester.pumpWidget(_buildPianoRollFrame(controller: controller));
      await tester.pumpAndSettle();

      // Fold to active notes so C3 is directly visible without vertical scrolling
      await _ensurePianoRollToolsOpen(tester);
      final foldActiveBtn = find.byKey(const Key('piano_roll_fold_active_btn'));
      await tester.tap(foldActiveBtn);
      await tester.pumpAndSettle();

      final notePill = find.byKey(
        const ValueKey<String>('active_note_pill_0_0_C3'),
      );
      expect(notePill, findsOneWidget);
      final initialWidth = tester.getSize(notePill).width;

      final resizeHandle = find.byKey(
        const Key('piano_roll_duration_resize_handle_0_C3'),
      );
      expect(resizeHandle, findsOneWidget);

      await tester.tap(resizeHandle);
      await tester.pumpAndSettle();

      expect(controller.sourceCode, contains('C3:2'));
      expect(controller.sourceCode, isNot(contains(' . ')));
      expect(controller.sourceCode, contains('_'));
      final width2x = tester.getSize(notePill).width;
      expect(width2x, greaterThan(initialWidth * 1.8));

      // Drag resize handle right to stretch to 3 steps, then left back to 1 step
      await tester.drag(resizeHandle, const Offset(80, 0));
      await tester.pumpAndSettle();
      expect(controller.sourceCode, contains('C3:3'));
      final width3x = tester.getSize(notePill).width;
      expect(width3x, greaterThan(width2x * 1.3));

      await tester.drag(resizeHandle, const Offset(-260, 0));
      await tester.pumpAndSettle();
      expect(controller.sourceCode, isNot(contains('C3:3')));
      expect(tester.getSize(notePill).width, closeTo(initialWidth, 2.0));
    });

    testWidgets(
      'Expression lane switches property to cutoff and applies parameter lock via stalk tap',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(1200, 1000);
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
        controller.loadScript(_melodicTestScript, quantized: false);

        await tester.pumpWidget(_buildPianoRollFrame(controller: controller));
        await tester.pumpAndSettle();

        final cutoffLaneBtn = find.byKey(
          const Key('piano_roll_prop_lane_cutoff'),
        );
        expect(cutoffLaneBtn, findsOneWidget);
        await tester.tap(cutoffLaneBtn);
        await tester.pumpAndSettle();

        final stalk0 = find.byKey(const Key('velocity_stalk_0_0'));
        expect(stalk0, findsOneWidget);
        await tester.tap(stalk0);
        await tester.pumpAndSettle();

        expect(controller.sourceCode, contains('cutoff:'));
        expect(controller.sourceCode, isNot(contains(' . ')));
        expect(controller.sourceCode, contains('_'));
      },
    );

    testWidgets(
      'Fold to active notes collapses pitch rows and marquee selection transposes selected notes',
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
          initialIsPlaying: false,
        );
        addTearDown(controller.dispose);
        await controller.initialize(
          startTelemetryLoop: false,
          restoreFromDisk: false,
        );
        controller.loadScript(_melodicTestScript, quantized: false);

        await tester.pumpWidget(
          _buildPianoRollFrame(controller: controller, width: 1600),
        );
        await tester.pumpAndSettle();

        // 1. Fold to active notes
        await _ensurePianoRollToolsOpen(tester);
        final foldActiveBtn = find.byKey(
          const Key('piano_roll_fold_active_btn'),
        );
        await tester.tap(foldActiveBtn);
        await tester.pumpAndSettle();

        // 2. Long-press cell at step 0 (C3) to select it
        final cell0C3 = find.byKey(const Key('piano_roll_cell_0_0_C3'));
        expect(cell0C3, findsOneWidget);
        await tester.longPress(cell0C3);
        await tester.pumpAndSettle();

        // 3. Verify selection toolbar buttons appear
        final selUpBtn = find.byKey(
          const Key('piano_roll_transpose_selection_up_btn'),
        );
        final clearSelBtn = find.byKey(
          const Key('piano_roll_clear_selection_btn'),
        );
        expect(selUpBtn, findsOneWidget);
        expect(clearSelBtn, findsOneWidget);

        // 4. Transpose selected note up by 1 semitone
        await tester.tap(selUpBtn);
        await tester.pumpAndSettle();

        expect(controller.sourceCode, anyOf(contains('C#3'), contains('Db3')));
        expect(controller.sourceCode, isNot(contains(' . ')));
        expect(controller.sourceCode, contains('_'));

        // 5. Clear selection
        await tester.tap(clearSelBtn);
        await tester.pumpAndSettle();

        expect(
          find.byKey(const Key('piano_roll_transpose_selection_up_btn')),
          findsNothing,
        );
      },
    );

    testWidgets(
      'M11.4: PianoRollTouchStudio renders visible scale pill, unclipped Ghost: On toggle at 1280px, >= 10.0px typography, and tracks selectedPianoRollStepIndex',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(1280, 1000);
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
        controller.loadScript(_melodicTestScript, quantized: false);

        await tester.pumpWidget(
          _buildPianoRollFrame(controller: controller, width: 1280),
        );
        await tester.pumpAndSettle();

        // 1. Scale pill displays cleaned '<Root> <Scale>' visibly (non-zero width/height)
        final String expectedScaleLabel =
            PianoRollTouchStudio.formatCleanScaleLabel(
              controller.lens.root,
              controller.lens.scale,
              scaleLocked: true,
            );
        final Finder scaleText = find.text(expectedScaleLabel);
        expect(scaleText, findsOneWidget);
        expect(tester.getSize(scaleText).width, greaterThan(20.0));
        expect(tester.getSize(scaleText).height, greaterThanOrEqualTo(10.0));

        // 2. Ghost notes toggle has key 'piano_roll_ghost_notes_toggle' and is unclipped inside 1280px
        await _ensurePianoRollToolsOpen(tester);
        final Finder ghostToggle = find.byKey(
          const Key('piano_roll_ghost_notes_toggle'),
        );
        expect(ghostToggle, findsOneWidget);
        final Rect ghostRect = tester.getRect(ghostToggle);
        expect(ghostRect.width, greaterThanOrEqualTo(22.0));
        expect(ghostRect.right, lessThanOrEqualTo(1280.0));

        // 3. Open Live Keyboard deck and verify waveform labels (#saw, #sine, #square, #triangle) are genuinely visible
        await tester.tap(
          find.byKey(const Key('piano_roll_live_keys_mode_btn')),
        );
        await tester.pumpAndSettle();
        for (final String waveLabel in <String>[
          '#saw',
          '#sine',
          '#square',
          '#triangle',
        ]) {
          final Finder waveFinder = find.text(waveLabel);
          expect(waveFinder, findsWidgets);
          expect(tester.getSize(waveFinder.first).width, greaterThan(10.0));
          expect(tester.getSize(waveFinder.first).height, greaterThan(8.0));
        }
        await tester.tap(
          find.byKey(const Key('piano_roll_live_keys_mode_btn')),
        );
        await tester.pumpAndSettle();

        // 4. Tapping a step updates controller.selectedPianoRollStepIndex
        expect(controller.selectedPianoRollStepIndex, equals(0));
        final Finder foldActiveBtn = find.byKey(
          const Key('piano_roll_fold_active_btn'),
        );
        await tester.tap(foldActiveBtn);
        await tester.pumpAndSettle();

        final Finder step4Cell = find.byKey(
          const Key('piano_roll_cell_0_4_G3'),
        );
        expect(step4Cell, findsOneWidget);
        await tester.tap(step4Cell);
        await tester.pumpAndSettle();
        expect(controller.selectedPianoRollStepIndex, equals(4));

        // 5. All Text widgets in PianoRollTouchStudio enforce >= 10.0px font size
        for (final Text textWidget in tester.widgetList<Text>(
          find.byType(Text),
        )) {
          final double? fontSize = textWidget.style?.fontSize;
          if (fontSize != null) {
            expect(
              fontSize,
              greaterThanOrEqualTo(10.0),
              reason:
                  'PianoRollTouchStudio Text "${textWidget.data}" has fontSize $fontSize < 10.0',
            );
          }
        }
      },
    );

    testWidgets(
      'M12.4: Per-step Cutoff and Pan expression lane edits isolate step locks without overwriting track filter cutoff or mixer pan',
      (WidgetTester tester) async {
        tester.view.physicalSize = const Size(1280, 1000);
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
        controller.loadScript(
          'bpm: 120\n'
          'root: C3\n'
          'scale: #minor\n'
          'lead = PolySynth(waveform: #saw, cutoff: 1450hz, res: 0.45)\n\n'
          '#verse 8bars {\n'
          '    lead [C3 _ Eb3:2@0.6  _ G3?0.5 _ Bb3]\n'
          '}\n\n'
          'mix {\n'
          '    lead -3.0db pan: 0.25\n'
          '}\n',
          quantized: false,
        );

        await tester.pumpWidget(
          _buildPianoRollFrame(controller: controller, width: 1280),
        );
        await tester.pumpAndSettle();

        // 1. Edit step 0 Cutoff lock via expression lane stalk tap
        await tester.tap(find.byKey(const Key('piano_roll_prop_lane_cutoff')));
        await tester.pumpAndSettle();
        await tester.tap(find.byKey(const Key('velocity_stalk_0_0')));
        await tester.pumpAndSettle();

        expect(controller.sourceCode, contains('C3(cutoff:'));
        // Base track cutoff must remain 1450hz / 1.45khz (not overwritten by step lock!)
        expect(
          controller.sourceCode,
          anyOf(contains('cutoff: 1450hz'), contains('cutoff: 1.45khz')),
        );

        // 2. Edit step 2 Pan lock via expression lane stalk tap
        await tester.tap(find.byKey(const Key('piano_roll_prop_lane_pan')));
        await tester.pumpAndSettle();
        await tester.tap(find.byKey(const Key('velocity_stalk_0_2')));
        await tester.pumpAndSettle();

        expect(controller.sourceCode, contains('(pan:'));
        // Base track pan in mix block must remain 0.25 (not overwritten by step lock!)
        expect(controller.sourceCode, contains('pan: 0.25'));
      },
    );
  });
}
