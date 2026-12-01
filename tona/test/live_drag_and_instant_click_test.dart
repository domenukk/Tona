import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';

TonaStudioController _createController() {
  final dir = Directory.systemTemp.createTempSync('tona_live_drag_test_');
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

void main() {
  testWidgets(
    'piano roll right-edge resize renders wider live ghost note BEFORE pointer release',
    (WidgetTester tester) async {
      final controller = _createController();
      controller.loadScript(
        'bpm: 120\n'
        'lead = PolySynth(cutoff: 2khz)\n'
        '#intro 4bars {\n'
        '  lead [C4@0.8 _ _ _  _ _ _ _]\n'
        '}\n'
        'song {\n'
        '  #intro\n'
        '}\n',
        quantized: false,
      );

      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: SizedBox(
              width: 900,
              height: 460,
              child: PianoRollTouchStudio(controller: controller),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      await tester.tap(
        find.byKey(const Key('piano_roll_tools_drawer_toggle_btn')),
      );
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('piano_roll_fold_active_btn')));
      await tester.pumpAndSettle();

      final notePillFinder = find.byKey(const Key('daw_active_note_pill_0_C4'));
      final resizeHandleFinder = find.byKey(
        const Key('piano_roll_duration_resize_handle_0_C4'),
      );
      expect(notePillFinder, findsOneWidget);
      expect(resizeHandleFinder, findsOneWidget);

      final initialWidth = tester.getSize(notePillFinder).width;
      final handleCenter = tester.getCenter(resizeHandleFinder);

      final gesture = await tester.startGesture(handleCenter);
      await gesture.moveBy(Offset(initialWidth * 1.6, 0.0));
      await tester.pump();

      final ghostFinder = find.byKey(
        const Key('piano_roll_live_drag_ghost_note'),
      );
      final hudFinder = find.byKey(const Key('piano_roll_live_drag_hud'));
      expect(
        ghostFinder,
        findsOneWidget,
        reason: 'Live resize ghost must appear mid-drag before pointer release',
      );
      expect(hudFinder, findsOneWidget);
      final ghostWidth = tester.getSize(ghostFinder).width;
      expect(
        ghostWidth,
        greaterThan(initialWidth * 1.75),
        reason: 'Live resize ghost must stretch across step columns mid-drag',
      );

      await gesture.up();
      await tester.pumpAndSettle();
    },
  );

  testWidgets(
    'piano roll note move renders translated live ghost note BEFORE pointer release',
    (WidgetTester tester) async {
      final controller = _createController();
      controller.loadScript(
        'bpm: 120\n'
        'lead = PolySynth(cutoff: 2khz)\n'
        '#intro 4bars {\n'
        '  lead [C4@0.8 _ _ _  D4@0.8 _ _ _]\n'
        '}\n'
        'song {\n'
        '  #intro\n'
        '}\n',
        quantized: false,
      );

      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: SizedBox(
              width: 900,
              height: 460,
              child: PianoRollTouchStudio(controller: controller),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      await tester.tap(
        find.byKey(const Key('piano_roll_tools_drawer_toggle_btn')),
      );
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('piano_roll_fold_active_btn')));
      await tester.pumpAndSettle();

      final notePillFinder = find.byKey(const Key('daw_active_note_pill_0_C4'));
      expect(notePillFinder, findsOneWidget);
      final pillRect = tester.getRect(notePillFinder);
      final bodyStart = Offset(
        pillRect.left + pillRect.width * 0.35,
        pillRect.center.dy,
      );

      final gesture = await tester.startGesture(bodyStart);
      await gesture.moveBy(Offset(pillRect.width * 2.0, -pillRect.height));
      await tester.pump();

      final ghostFinder = find.byKey(
        const Key('piano_roll_live_drag_ghost_note'),
      );
      expect(
        ghostFinder,
        findsOneWidget,
        reason: 'Live move ghost must appear mid-drag before dropping',
      );
      final ghostRect = tester.getRect(ghostFinder);
      expect(
        ghostRect.left,
        greaterThan(pillRect.left + pillRect.width * 1.4),
        reason: 'Live move ghost must track horizontal step drag immediately',
      );

      await gesture.up();
      await tester.pumpAndSettle();
    },
  );

  testWidgets('velocity stalk drag updates readout immediately during drag', (
    WidgetTester tester,
  ) async {
    final controller = _createController();
    const seq = MelodicSequenceLens(
      sequenceIndex: 0,
      instrumentId: 'lead',
      methodName: 'play',
      sectionName: 'intro',
      stepDurationBeats: 0.25,
      arraySpan: SourceByteSpan(startByte: 0, endByte: 10, line: 1, column: 1),
      steps: <PianoRollStep>[
        PianoRollStep(
          stepIndex: 0,
          isRest: false,
          pitches: <PianoRollPitch>[
            PianoRollPitch(noteName: 'C4', midi: 60, freqHz: 261.63),
          ],
          chordSymbol: null,
          velocity: 0.50,
          durationSteps: 1.0,
          probability: 1.0,
        ),
      ],
    );

    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: SizedBox(
            width: 360,
            height: 160,
            child: DawVelocityAndArticulationLane(
              seq: seq,
              controller: controller,
            ),
          ),
        ),
      ),
    );
    await tester.pump();
    expect(find.text('50%'), findsOneWidget);

    final stalkFinder = find.byKey(const Key('velocity_stalk_0_0'));
    final gesture = await tester.startGesture(tester.getCenter(stalkFinder));
    await gesture.moveBy(const Offset(0.0, -28.0));
    await tester.pump();

    expect(
      find.text('50%'),
      findsNothing,
      reason: 'Velocity stalk readout must update live while dragging',
    );
    await gesture.up();
    await tester.pumpAndSettle();
  });

  test(
    'tooltip waitDuration avoids accidental hover occlusion over rulers',
    () {
      expect(
        StudioThemeData.nordicObsidian.tooltipTheme.waitDuration,
        greaterThanOrEqualTo(const Duration(milliseconds: 700)),
      );
    },
  );
}
