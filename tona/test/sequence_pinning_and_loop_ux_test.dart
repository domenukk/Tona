import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';

TonaStudioController _createController() {
  final dir = Directory.systemTemp.createTempSync('tona_seq_loop_test_');
  addTearDown(() {
    if (dir.existsSync()) {
      dir.deleteSync(recursive: true);
    }
  });
  final controller = TonaStudioController(
    bridge: TonaRustBridge.open(storageDirPath: dir.path),
    initialIsPlaying: false,
  );
  addTearDown(controller.dispose);
  return controller;
}

const String _kTwoSectionPinningScript = '''
bpm: 128
root: C3
scale: #minor

kick  = Drum(#kick, punch: 0.72, decay: 210ms, gain: 0.92)
clap  = Drum(#clap, decay: 210ms, gain: 0.78)
sub   = PolySynth(waveform: #saw, cutoff: 420hz, gain: 0.85)
lead  = PolySynth(waveform: #saw, cutoff: 3.6khz, gain: 0.72)

#intro 4bars {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    clap [x(3, 8)]
    sub  [C2 _ Eb2 _  G2 _ Bb2 _]
    lead [C4 _ Eb4 _  G4 _ F4 _]
}

#drop 4bars {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    clap [_ _ X _  _ _ X _  _ _ X _  _ _ X _]
    sub  [C2 _ C2 _  Ab1 _ Bb1 _]
    lead [G4 _ F4 _  Eb4 _ D4 _]
}

mix {
    kick 0db
    clap -2db
    sub  -3db
    lead -4db
}

song {
    #intro
    #drop
}
''';

void main() {
  testWidgets(
    'Piano Roll stays pinned to edited section/melody when song advances across sections, seeks, track selects, and index shifts',
    (WidgetTester tester) async {
      final controller = _createController();
      controller.loadScript(_kTwoSectionPinningScript, quantized: false);

      tester.view.physicalSize = const Size(1280, 800);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: SizedBox(
              width: 960,
              height: 420,
              child: PianoRollTouchStudio(controller: controller),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      // Select `lead` in `#intro` (sequence index 1).
      controller.selectMelodicSequence(1);
      await tester.pumpAndSettle();
      expect(controller.activeMelodicSequence?.instrumentId, 'lead');
      expect(
        controller.activeMelodicSequence?.sectionName.replaceFirst('#', ''),
        'intro',
      );

      // Start playback and advance playhead into `#drop` (bar 5.1 = beat 18.0).
      controller.play();
      controller.seekToBeat(18.0);
      controller.stepAudioAndCaptureTelemetry(simulatedElapsedMicros: 250000);
      await tester.pump();

      expect(controller.telemetry.activeSection?.replaceFirst('#', ''), 'drop');
      // Editing a note while playback is in `#drop` MUST keep `lead` `#intro` open!
      controller.upsertPolyphonicPianoRollNote(
        seqIndex: controller.selectedMelodicSequenceIndex,
        stepIndex: 1,
        noteName: 'D4',
        velocity: 0.82,
        durationSteps: 1.0,
      );
      await tester.pump();
      expect(controller.activeMelodicSequence?.instrumentId, 'lead');
      expect(
        controller.activeMelodicSequence?.sectionName.replaceFirst('#', ''),
        'intro',
        reason:
            'Editing a note while playing in #drop must never switch to #drop',
      );

      // Re-selecting `lead` or switching to `sub` while playhead is in `#drop`
      // must preserve the `#intro` editing section rather than jumping to `#drop`!
      controller.selectInstrument('lead');
      await tester.pump();
      expect(
        controller.activeMelodicSequence?.sectionName.replaceFirst('#', ''),
        'intro',
      );
      controller.selectInstrument('sub');
      await tester.pump();
      expect(controller.activeMelodicSequence?.instrumentId, 'sub');
      expect(
        controller.activeMelodicSequence?.sectionName.replaceFirst('#', ''),
        'intro',
      );

      // Pausing and scrubbing the ruler into `#drop` must not switch the edited sequence.
      controller.pause();
      controller.seekToBeat(20.0);
      await tester.pump();
      expect(controller.activeMelodicSequence?.instrumentId, 'sub');
      expect(
        controller.activeMelodicSequence?.sectionName.replaceFirst('#', ''),
        'intro',
      );

      // Pin `lead` in `#drop`, then insert a brand-new melodic line inside `#intro`
      // (shifting `lead` `#drop`'s sequence index from 3 -> 4): must stay on `lead` `#drop`!
      final leadDropIdx = controller.lens.melodicSequences.indexWhere(
        (s) =>
            s.instrumentId == 'lead' &&
            s.sectionName.replaceFirst('#', '') == 'drop',
      );
      expect(leadDropIdx, greaterThanOrEqualTo(0));
      controller.selectMelodicSequence(leadDropIdx);
      await tester.pump();

      final updated = controller.sourceCode
          .replaceFirst(
            'mix {',
            'pad = PolySynth(cutoff: 2khz)\n\nmix {\n    pad 0db',
          )
          .replaceFirst(
            '#intro 4bars {',
            '#intro 4bars {\n    pad [C4@0.7 _ Eb4@0.7 _]',
          );
      controller.loadScript(updated, quantized: false);
      await tester.pump();

      expect(controller.activeMelodicSequence?.instrumentId, 'lead');
      expect(
        controller.activeMelodicSequence?.sectionName.replaceFirst('#', ''),
        'drop',
        reason:
            'Inserting an earlier sequence must re-anchor selection to lead #drop, not shift to sub #drop',
      );
    },
  );

  testWidgets(
    'Piano Roll vertical scroll stays stationary when adding notes outside initial min/max range',
    (WidgetTester tester) async {
      final controller = _createController();
      controller.loadScript(_kTwoSectionPinningScript, quantized: false);

      tester.view.physicalSize = const Size(1280, 800);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: SizedBox(
              width: 960,
              height: 260,
              child: PianoRollTouchStudio(controller: controller),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      final listFinder = find.descendant(
        of: find.byKey(AppConstants.pianoRollCanvasKey),
        matching: find.byType(ListView),
      );
      expect(listFinder, findsOneWidget);
      final initialOffset =
          tester.widget<ListView>(listFinder).controller!.offset;

      // Add a note higher than the existing max note in `sub·intro`.
      controller.upsertPolyphonicPianoRollNote(
        seqIndex: 0,
        stepIndex: 1,
        noteName: 'G2',
        velocity: 0.8,
        durationSteps: 1.0,
      );
      await tester.pumpAndSettle();

      final afterOffset =
          tester.widget<ListView>(listFinder).controller!.offset;
      expect(
        afterOffset,
        closeTo(initialOffset, 0.5),
        reason: 'Adding a note must not jump Piano Roll vertical scroll offset',
      );
    },
  );

  testWidgets(
    'Drum Matrix stays pinned to #intro when playback advances into #drop, and 1-click Loop buttons loop sections',
    (WidgetTester tester) async {
      final controller = _createController();
      controller.loadScript(_kTwoSectionPinningScript, quantized: false);

      tester.view.physicalSize = const Size(1280, 800);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: SizedBox(
              width: 1100,
              height: 320,
              child: DrumMatrixTouchStudio(controller: controller),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      // Advance playback into `#drop`: Drum Matrix must stay on `#intro` (where `clap` is Euclidean 3/8).
      controller.play();
      controller.seekToBeat(18.0);
      controller.stepAudioAndCaptureTelemetry(simulatedElapsedMicros: 250000);
      await tester.pump();

      final introPat = controller.lens.drumPatterns.firstWhere(
        (d) =>
            d.sectionName.replaceFirst('#', '') == 'intro' &&
            d.instrumentId == 'kick',
      );
      expect(
        find.byKey(Key('drum_pattern_row_card_${introPat.patternIndex}')),
        findsOneWidget,
        reason:
            'Drum Matrix must remain pinned to #intro when song advances to #drop',
      );

      // One-click Drum Matrix `Loop` button loops `#intro` (`0..16` beats) and seeks inside it!
      final drumLoopBtn = find.byKey(const Key('drum_matrix_loop_section_btn'));
      expect(drumLoopBtn, findsOneWidget);
      await tester.tap(drumLoopBtn);
      await tester.pump();

      expect(controller.isSectionLooped('intro'), isTrue);
      expect(controller.transport.loopEnabled, isTrue);
      expect(controller.transport.loopStartBeat, closeTo(0.0, 0.1));
      expect(controller.transport.loopEndBeat, closeTo(16.0, 0.1));

      // Clicking again turns section looping off cleanly.
      await tester.tap(drumLoopBtn);
      await tester.pump();
      expect(controller.transport.loopEnabled, isFalse);
      controller.pause();
    },
  );

  testWidgets(
    'Piano Roll 1-click Loop button and Timeline loop brace label work seamlessly',
    (WidgetTester tester) async {
      final controller = _createController();
      controller.loadScript(_kTwoSectionPinningScript, quantized: false);

      tester.view.physicalSize = const Size(1280, 800);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: Column(
              children: <Widget>[
                SizedBox(
                  width: 1200,
                  height: 340,
                  child: CenterArrangementTimeline(
                    controller: controller,
                    studioTheme: StudioThemeData.nordicObsidian,
                  ),
                ),
                SizedBox(
                  width: 1200,
                  height: 280,
                  child: PianoRollTouchStudio(controller: controller),
                ),
              ],
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      // Select `lead·drop` and click Piano Roll `Loop` pill -> loops bars 5–9 (`16..32` beats)!
      final leadDropIdx = controller.lens.melodicSequences.indexWhere(
        (s) =>
            s.instrumentId == 'lead' &&
            s.sectionName.replaceFirst('#', '') == 'drop',
      );
      controller.selectMelodicSequence(leadDropIdx);
      await tester.pumpAndSettle();

      final prLoopBtn = find.byKey(const Key('piano_roll_loop_section_btn'));
      expect(prLoopBtn, findsOneWidget);
      await tester.tap(prLoopBtn);
      await tester.pumpAndSettle();

      expect(controller.isSectionLooped('drop'), isTrue);
      expect(controller.transport.loopStartBeat, closeTo(16.0, 0.1));
      expect(controller.transport.loopEndBeat, closeTo(32.0, 0.1));
      expect(controller.formatLoopBarRangeLabel(), '5–9');
      expect(find.textContaining('5–9'), findsWidgets);
    },
  );

  testWidgets(
    'Switching presets reconciles stale selectedInstrumentId and renders explicit :2bars Piano Roll grids without overlap',
    (WidgetTester tester) async {
      tester.view.physicalSize = const Size(1280, 800);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      final controller = _createController();
      expect(controller.selectedInstrumentId, isNot('pedal'));

      const lydianScript = '''
bpm: 78
root: F3
scale: #lydian

pedal = PolySynth(waveform: #saw, cutoff: 145hz, gain: 0.54)

#drift 4bars {
    pedal [F1@0.8:2bars  G1@0.78:2bars]
}

song {
    #drift
}
''';
      controller.loadNamedPresetScript(
        name: 'Lydian Glass Ambient',
        code: lydianScript,
      );
      expect(controller.selectedInstrumentId, 'pedal');

      final seq = controller.lens.melodicSequences.first;
      expect(isSequentialExplicitDurationGrid(seq.steps), isTrue);
      expect(explicitGridStepStartBeats(seq.steps, 0), closeTo(0.0, 0.01));
      expect(explicitGridStepStartBeats(seq.steps, 1), closeTo(8.0, 0.01));
      expect(formatExplicitMusicalDurationBadge(32.0), '2bars');
      expect(formatExplicitMusicalDurationBadge(16.0), '1bar');

      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: StudioThemeScope(
              theme: controller.themeManager.theme,
              themeManager: controller.themeManager,
              child: PianoRollTouchStudio(controller: controller),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      // Column headers show true musical bar positions (`1.1` and `3.1`, not `1.2`).
      expect(
        find.descendant(
          of: find.byKey(const Key('piano_roll_beat_ruler_step_0')),
          matching: find.text('1.1'),
        ),
        findsOneWidget,
      );
      expect(
        find.descendant(
          of: find.byKey(const Key('piano_roll_beat_ruler_step_1')),
          matching: find.text('3.1'),
        ),
        findsOneWidget,
      );
      // Human-readable duration badge (`2bars`, never raw `:32`).
      expect(find.text('2bars'), findsNWidgets(2));
      expect(find.text(':32'), findsNothing);
      // F1 at step 0 must stay confined to column 0 (same width as G1 at step 1).
      final f1Rect = tester.getRect(
        find.byKey(const ValueKey<String>('active_note_pill_0_0_F1')),
      );
      final g1Rect = tester.getRect(
        find.byKey(const ValueKey<String>('active_note_pill_0_1_G1')),
      );
      expect(f1Rect.width, closeTo(g1Rect.width, 2.0));
      expect(f1Rect.right, lessThanOrEqualTo(g1Rect.left + 2.0));
    },
  );

  testWidgets(
    'Default starter (Neon Arcade 1994) renders cleanly in Timeline & Piano Roll and loops #pump_groove',
    (WidgetTester tester) async {
      final controller = _createController();
      controller.loadScript(
        AppConstants.defaultStarterScript,
        quantized: false,
      );

      tester.view.physicalSize = const Size(1280, 800);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: Column(
              children: <Widget>[
                SizedBox(
                  width: 1200,
                  height: 340,
                  child: CenterArrangementTimeline(
                    controller: controller,
                    studioTheme: StudioThemeData.nordicObsidian,
                  ),
                ),
                SizedBox(
                  width: 1200,
                  height: 280,
                  child: PianoRollTouchStudio(controller: controller),
                ),
              ],
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      expect(
        controller.activePresetName,
        AppConstants.defaultStarterProjectName,
      );
      expect(controller.transport.bpm, closeTo(76.0, 0.01));
      expect(controller.transport.loopEndBeat, closeTo(136.0, 0.01));

      final grooveIdx = controller.lens.melodicSequences.indexWhere(
        (s) => s.sectionName.replaceFirst('#', '') == 'pump_groove',
      );
      expect(grooveIdx, greaterThanOrEqualTo(0));
      controller.selectMelodicSequence(grooveIdx);
      await tester.pumpAndSettle();

      final prLoopBtn = find.byKey(const Key('piano_roll_loop_section_btn'));
      expect(prLoopBtn, findsOneWidget);
      await tester.tap(prLoopBtn);
      await tester.pumpAndSettle();

      expect(controller.isSectionLooped('pump_groove'), isTrue);
      expect(controller.transport.loopStartBeat, closeTo(8.0, 0.1));
      expect(controller.transport.loopEndBeat, closeTo(40.0, 0.1));
    },
  );
}
