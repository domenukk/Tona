import 'dart:async' show unawaited;
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/features/midi/midi.dart';

import 'test_font_loader.dart';

final class _SilentWebAudioDriver extends WebAudioDriver {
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
  void noteOff(String noteName) {}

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

const String _kPass4SongScript = '''
bpm: 124
root: A2
scale: #minor

macro space = 0.50 {
    lead.cutoff: 800hz..14khz
}

macro drive = 0.45 {
    bass.drive: 0.1..0.6
}

kick = Drum(#kick, gain: 0.75)
bass = PolySynth(waveform: #saw, cutoff: 260hz, drive: 0.20, gain: 0.64)
chords = PolySynth(waveform: #tine, cutoff: 3.6khz, gain: 0.58)
lead = PolySynth(waveform: #supersaw, cutoff: 2000hz, res: 0.18, gain: 0.56)

#loop 4bars {
    kick   [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    bass   [A2 _ _ A2  _ _ C3 _  _ _ G2 _  _ _ E2 _]
    chords [A3 _ _ _  F3 _ _ _  D3 _ _ _  E3 _ _ _]
    lead   [_ _ E4 _  _ C4 _ _  A3 _ _ D4  _ _ B3 _]
}

song {
    #loop
}
''';

Future<void> _configureViewport(WidgetTester tester, Size size) async {
  await tester.binding.setSurfaceSize(size);
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() async {
    await tester.binding.setSurfaceSize(null);
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });
}

Future<void> _settleUi(WidgetTester tester) async {
  await tester.pump();
  await tester.pump(const Duration(milliseconds: 260));
  await tester.pump(const Duration(milliseconds: 80));
}

Future<TonaStudioController> _createController(String tag) async {
  final dir = Directory.systemTemp.createTempSync('tona_pass4_${tag}_');
  addTearDown(() {
    if (dir.existsSync()) {
      dir.deleteSync(recursive: true);
    }
  });
  final controller = TonaStudioController(
    bridge: TonaRustBridge.open(storageDirPath: dir.path),
    webAudioDriver: _SilentWebAudioDriver(),
    initialScript: _kPass4SongScript,
    initialIsPlaying: false,
  );
  addTearDown(controller.dispose);
  await controller.initialize(
    startTelemetryLoop: false,
    restoreFromDisk: false,
  );
  controller.loadScript(_kPass4SongScript, quantized: false);
  return controller;
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  setUp(KeyboardMidiInputRouter.resetInstance);

  group('Pass 4 — End-to-End Musical UI & Code Usability Verification', () {
    testWidgets(
      '1. Piano Roll resets step index on sequence switch, stamps chords on step root pitches, renders 4B bar ruler (1.1..4.1), & updates Key/Scale via picker',
      (WidgetTester tester) async {
        await _configureViewport(tester, const Size(1440, 900));
        final controller = await _createController('pr_chords_and_bars');
        controller.dockingEngine.setLeftCollapsed(true);
        controller.dockingEngine.closeRightDock();
        controller.dockingEngine.setBottomCollapsed(false);

        await tester.pumpWidget(
          TonaLiveStudioApp(
            controller: controller,
            initialShowCodeEditor: false,
          ),
        );
        await _settleUi(tester);

        // Select lead (seqIndex 2), set step 14, then switch to chords (seqIndex 1) -> resets step to 0!
        controller.selectMelodicSequence(2);
        controller.selectPianoRollStep(14);
        expect(controller.selectedPianoRollStepIndex, equals(14));
        controller.selectMelodicSequence(1);
        expect(controller.selectedPianoRollStepIndex, equals(0));

        await tester.tap(
          find.byKey(BottomDetailTrayKeys.patternSubModePianoRoll),
        );
        await _settleUi(tester);
        if (find
                .byKey(const Key('piano_roll_chord_stamp_maj7'))
                .evaluate()
                .isEmpty &&
            find
                .byKey(const Key('bottom_detail_split_rack_toggle'))
                .evaluate()
                .isNotEmpty) {
          await tester.tap(
            find.byKey(const Key('bottom_detail_split_rack_toggle')),
          );
          await _settleUi(tester);
        }

        // Step 0 of chords has A3 -> stamping m9 builds <A3 C4 E4 G4 B4>
        await tester.tap(find.byKey(const Key('piano_roll_chord_stamp_m9')));
        await _settleUi(tester);
        expect(controller.sourceCode, contains('<A3 C4 E4 G4 B4>'));

        // Step 4 of chords has F3 -> stamping maj7 builds <F3 A3 C4 E4> (NOT Amaj7!)
        controller.selectPianoRollStep(4);
        await _settleUi(tester);
        await tester.tap(find.byKey(const Key('piano_roll_chord_stamp_maj7')));
        await _settleUi(tester);
        expect(controller.sourceCode, contains('<F3 A3 C4 E4>'));
        expect(controller.lens.diagnostics, isEmpty);

        // Expand chords to 4B (64 steps): at 1440px fit (< 22px/step) ruler shows compact 1..4;
        // at >= 22px/step (1920px wide) ruler shows full 1.1..4.1 bar.beat headers.
        await tester.tap(find.byKey(const Key('piano_roll_bars_4')));
        await _settleUi(tester);
        final chordsSeq = controller.lens.melodicSequences[1];
        expect(chordsSeq.steps.length, equals(64));
        for (final (int stepIdx, String compactBar) in const <(int, String)>[
          (0, '1'),
          (16, '2'),
          (32, '3'),
          (48, '4'),
        ]) {
          expect(
            find.descendant(
              of: find.byKey(Key('piano_roll_beat_ruler_step_$stepIdx')),
              matching: find.text(compactBar),
            ),
            findsOneWidget,
            reason: 'Expected compact bar $compactBar on ruler step $stepIdx',
          );
        }
        await tester.binding.setSurfaceSize(const Size(1920, 900));
        tester.view.physicalSize = const Size(1920, 900);
        await _settleUi(tester);
        for (final (int stepIdx, String expectedBar) in const <(int, String)>[
          (0, '1.1'),
          (16, '2.1'),
          (32, '3.1'),
          (48, '4.1'),
        ]) {
          expect(
            find.descendant(
              of: find.byKey(Key('piano_roll_beat_ruler_step_$stepIdx')),
              matching: find.text(expectedBar),
            ),
            findsOneWidget,
            reason: 'Expected $expectedBar on ruler step $stepIdx',
          );
        }
        await tester.binding.setSurfaceSize(const Size(1440, 900));
        tester.view.physicalSize = const Size(1440, 900);
        await _settleUi(tester);

        // Open Key & Scale Picker (`▾`) -> switch to F# Dorian -> Done
        await tester.tap(find.byKey(const Key('piano_roll_scale_picker_btn')));
        await _settleUi(tester);
        expect(
          find.byKey(const Key('piano_roll_scale_picker_dialog')),
          findsOneWidget,
        );
        await tester.tap(find.byKey(const Key('scale_picker_root_F#')));
        await _settleUi(tester);
        await tester.tap(find.byKey(const Key('scale_picker_mode_dorian')));
        await _settleUi(tester);
        await tester.tap(find.byKey(const Key('scale_picker_done_btn')));
        await _settleUi(tester);
        expect(controller.sourceCode, contains('root: F#2'));
        expect(controller.sourceCode, contains('scale: #dorian'));
      },
    );

    testWidgets(
      '2. Code Editor live typing, jargon-free diagnostics, Format button, track-scoped Scrub titles, & multi-file stem creation',
      (WidgetTester tester) async {
        await _configureViewport(tester, const Size(1440, 900));
        final controller = await _createController('code_editor_full');
        controller.selectInstrument('lead');
        controller.setCodeDrawerVisible(true);

        await tester.pumpWidget(
          TonaLiveStudioApp(
            controller: controller,
            initialShowCodeEditor: true,
          ),
        );
        await _settleUi(tester);
        expect(find.byType(TonaCodeEditorPanel), findsOneWidget);

        // Verify compact Scrub cards include owner prefix (e.g. `lead.waveform`, never bare `waveform`)
        final titleBadges = find.byWidgetPredicate(
          (Widget w) => (w.key?.toString() ?? '').contains(
            'in_code_value_title_badge_lead_waveform_',
          ),
        );
        expect(titleBadges, findsOneWidget);
        expect(
          find.descendant(
            of: titleBadges,
            matching: find.textContaining('lead.'),
          ),
          findsOneWidget,
        );

        // Introduce invalid '?' step modifier in code -> verify diagnostics strip strips internal jargon
        final textField = find.byKey(AppConstants.codeEditorTextFieldKey);
        expect(textField, findsOneWidget);
        final brokenCode =
            'broken = UnknownMod(foo: ???)\n${controller.activeFileSourceCode}';
        await tester.enterText(textField, brokenCode);
        await tester.pump(const Duration(milliseconds: 300));
        await _settleUi(tester);
        expect(
          find.byKey(const Key('editor_diagnostics_strip_card')),
          findsOneWidget,
        );
        final diagText =
            tester
                .widget<Text>(
                  find.descendant(
                    of: find.byKey(
                      const Key('editor_diagnostic_message_badge'),
                    ),
                    matching: find.byType(Text),
                  ),
                )
                .data ??
            '';
        expect(diagText, isNot(contains('RemovedSpelling')));
        expect(diagText, isNot(contains('SPEC.md')));

        // Replace with valid new track in code + click Format -> verify track appears in UI & zero errors
        final withArp = controller.activeFileSourceCode
            .replaceFirst('broken = UnknownMod(foo: ???)\n', '')
            .replaceFirst(
              '#loop 4bars {',
              'arp = PolySynth(waveform: #triangle, cutoff: 1800hz)\n\n#loop 4bars {\n    arp [A4 _ E4 _  C4 _ A3 _  E4 _ C4 _  G4 _ E4 _]',
            );
        await tester.enterText(textField, withArp);
        await tester.pump(const Duration(milliseconds: 300));
        await _settleUi(tester);
        await tester.tap(find.byKey(AppConstants.formatCodeButtonKey));
        await _settleUi(tester);

        expect(
          find.byKey(const Key('editor_diagnostics_strip_card')),
          findsNothing,
        );
        expect(
          controller.lens.instruments.any((i) => i.instrumentId == 'arp'),
          isTrue,
        );

        // Click '+' next to main tab to spawn a multi-file stem tab
        await tester.tap(
          find.byKey(const Key('add_workspace_track_file_button')),
        );
        await _settleUi(tester);
        expect(controller.workspaceTrackFiles.length, greaterThanOrEqualTo(2));
      },
    );

    testWidgets(
      '3. Live Session kHz macro readout & Projects modal Starter Groove title SSoT',
      (WidgetTester tester) async {
        await _configureViewport(tester, const Size(1440, 900));
        final controller = await _createController('live_and_projects_ssot');
        controller.loadNamedPresetScript(
          name: 'Starter Groove',
          code: _kPass4SongScript,
        );
        controller.selectInstrument('lead');
        if (!controller.sessionMatrixMode) {
          controller.toggleArrangementSessionMode();
        }

        await tester.pumpWidget(
          TonaLiveStudioApp(
            controller: controller,
            initialShowCodeEditor: false,
          ),
        );
        await _settleUi(tester);

        // Live macro knob 1 displays 2.0 kHz (not 2000 Hz)
        expect(
          find.descendant(
            of: find.byKey(const Key('live_macro_knob_1')),
            matching: find.text('2.0 kHz'),
          ),
          findsOneWidget,
        );

        // Open Projects modal -> active placeholder 'Live Studio Session' displays as 'Starter Groove'
        final hostContext = tester.element(find.byType(Scaffold).first);
        unawaited(ProjectManagerDialog.show(hostContext, controller));
        await _settleUi(tester);
        expect(find.byKey(const Key('project_manager_dialog')), findsOneWidget);
        expect(
          find.descendant(
            of: find.byKey(const Key('project_manager_dialog')),
            matching: find.text('Starter Groove'),
          ),
          findsOneWidget,
        );
      },
    );
  });
}
