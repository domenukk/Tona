import 'dart:ui' as ui;

import 'package:flutter/gestures.dart' show kSecondaryMouseButton;
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/main.dart';
import 'package:tona/src/core/bridge/web_audio/web_audio_driver.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';
import 'package:tona/src/features/studio/arrangement_clip_painters.dart';
import 'package:tona/src/features/studio/arrangement_minimap.dart';
import 'package:tona/src/features/studio/timeline_comp_and_warp_extension.dart';
import 'package:tona/src/features/studio/timeline_ruler_and_markers.dart';

import 'test_font_loader.dart';

final class _SilentTestWebAudioDriver extends WebAudioDriver {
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

void _configureDesktopViewport(WidgetTester tester) {
  tester.view.physicalSize = const Size(1440, 900);
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() {
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });
}

Future<TonaStudioController> _createInitializedController({
  String? script,
}) async {
  final controller = TonaStudioController(
    bridge: TonaRustBridge.open(),
    webAudioDriver: _SilentTestWebAudioDriver(),
    initialIsPlaying: false,
  );
  await controller.initialize(
    startTelemetryLoop: false,
    restoreFromDisk: false,
  );
  if (script != null) {
    controller.updateSourceCode(script);
  }
  return controller;
}

Future<void> _dragInSteps(
  WidgetTester tester,
  Finder target,
  Offset totalDelta, {
  int steps = 12,
  Offset? startAt,
}) async {
  final gesture = await tester.startGesture(
    startAt ?? tester.getCenter(target),
  );
  await tester.pump();
  final step = totalDelta / steps.toDouble();
  for (int i = 0; i < steps; i++) {
    await gesture.moveBy(step);
    await tester.pump(const Duration(milliseconds: 8));
  }
  await gesture.up();
  await tester.pumpAndSettle();
}

const String _kMidSongOddMeterScript = '''
bpm: 120
meter: 4/4

lead = PolySynth(cutoff: 1400hz, res: 0.25)
sub = Sub(cutoff: 320hz, res: 0.20)
vox = Audio("audio/vox_hook.wav")

#intro 2bars {
    lead [C4 _ E4 _  G4 _ B4 _]
    sub [C2 _ _ _  G1 _ _ _]
}

song {
    #intro
    lead 1 #intro dur: 2bars name: "lead_c1"
    sub 2 #intro dur: 1bar name: "sub_c1"
    meter 1: 4/4  3: 7/8  5: 5/8
}
''';

void main() {
  setUpAll(() async {
    await loadRealTestFonts();
  });

  group(
    'M41.7: 2D Clip Drag, Odd-Meter Snap/Grid/Ruler, Cmd+L Loop, Stretch/Slip/Fades & [-60,+6] dB Header',
    () {
      testWidgets(
        '1. [P0-1] Pure vertical & diagonal body drags move clips across tracks with 0.0 dB gain hijack, while header clip_gain_badge & Ctrl+Alt+drag adjust clip gain',
        (WidgetTester tester) async {
          _configureDesktopViewport(tester);
          final controller = await _createInitializedController(
            script: _kMidSongOddMeterScript,
          );
          addTearDown(controller.dispose);

          controller.arranger.insertClipBlock(
            const ArrangementClipBlock(
              clipId: 'lead_drag_clip',
              trackId: 'lead',
              startBeat: 0.0,
              lengthBeats: 4.0,
              label: 'Lead Phrase',
              gainDb: 0.0,
            ),
          );
          controller.arranger.insertClipBlock(
            const ArrangementClipBlock(
              clipId: 'sub_anchor_clip',
              trackId: 'sub',
              startBeat: 12.0,
              lengthBeats: 4.0,
              label: 'Sub Anchor',
              gainDb: 0.0,
            ),
          );

          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: CenterArrangementTimeline(
                  controller: controller,
                  studioTheme: StudioThemeData.nordicObsidian,
                ),
              ),
            ),
          );
          await tester.pumpAndSettle();

          final bodyFinder = find.byKey(
            const Key('clip_slip_handle_lead_drag_clip'),
          );
          expect(bodyFinder, findsOneWidget);

          // A. Pure vertical drag down by 1 track row (+60 px): must move `lead` -> `sub` WITHOUT blasting gainDb!
          await _dragInSteps(tester, bodyFinder, const Offset(0.0, 62.0));
          final movedVertical = controller.arranger.findClipBlock(
            'lead_drag_clip',
          );
          expect(movedVertical, isNotNull);
          expect(
            movedVertical!.gainDb,
            closeTo(0.0, 1e-4),
            reason:
                'Vertical clip drag must NEVER hijack clip gain (+14 dB bug)',
          );
          expect(movedVertical.trackId, equals('sub'));
          expect(movedVertical.startBeat, closeTo(0.0, 1e-4));

          // B. Diagonal 2D drag up & right (-62 px Y, +112 px X at 28 px/beat = +4.0 beats): moves `sub` -> `lead` at beat 4.0!
          await _dragInSteps(tester, bodyFinder, const Offset(112.0, -62.0));
          final movedDiagonal = controller.arranger.findClipBlock(
            'lead_drag_clip',
          );
          expect(movedDiagonal, isNotNull);
          expect(movedDiagonal!.trackId, equals('lead'));
          expect(movedDiagonal.startBeat, closeTo(4.0, 1e-3));
          expect(movedDiagonal.gainDb, closeTo(0.0, 1e-4));

          // C. Dedicated header `clip_gain_badge_<id>` adjusts clip gain cleanly.
          controller.selectArrangementClip('lead_drag_clip', trackId: 'lead');
          await tester.pumpAndSettle();
          final gainBadge = find.byKey(
            const Key('clip_gain_badge_lead_drag_clip'),
          );
          expect(gainBadge, findsOneWidget);
          await _dragInSteps(tester, gainBadge, const Offset(0.0, -40.0));
          final afterBadgeGain =
              controller.arranger.findClipBlock('lead_drag_clip')!;
          expect(afterBadgeGain.gainDb, greaterThan(3.5));
          expect(afterBadgeGain.trackId, equals('lead'));

          // D. Holding Ctrl+Alt while dragging vertically on clip body adjusts gain without moving tracks.
          await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
          await tester.sendKeyDownEvent(LogicalKeyboardKey.altLeft);
          await _dragInSteps(tester, bodyFinder, const Offset(0.0, 40.0));
          await tester.sendKeyUpEvent(LogicalKeyboardKey.altLeft);
          await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
          await tester.pumpAndSettle();
          final afterCtrlAlt =
              controller.arranger.findClipBlock('lead_drag_clip')!;
          expect(afterCtrlAlt.gainDb, lessThan(afterBadgeGain.gainDb - 3.5));
          expect(afterCtrlAlt.trackId, equals('lead'));
        },
      );

      testWidgets(
        '2. [P0-3] Odd meters (7/8, 5/8), mid-song meter changes, /8 pulse ruler ticks, & wired tripletGridEnabled snap and paint bar-locally',
        (WidgetTester tester) async {
          _configureDesktopViewport(tester);
          final controller = await _createInitializedController(
            script: _kMidSongOddMeterScript,
          );
          addTearDown(controller.dispose);

          // A. Pure 7/8 (`3.5` beats/bar) at default zoom (`pxPerBeat = 28.0`) snaps Bar 2 (`3.46`) to `3.5` (never `4.0`!)
          controller.transport.setTimeSignature('7/8', emitIntent: false);
          controller.updateSourceCode(
            'bpm: 120\nmeter: 7/8\nlead = PolySynth()\n#s 2bars { lead [C4 _ E4 _ G4 _ B4] }\nsong { #s }\n',
          );
          controller.arranger.setPxPerBeat(28.0);
          expect(
            controller.arranger.snapBeatToGrid(3.46, magneticSnapEnabled: true),
            closeTo(3.5, 1e-6),
          );
          expect(
            controller.arranger.snapBeatToGrid(6.92, magneticSnapEnabled: true),
            closeTo(7.0, 1e-6),
          );

          // B. Pure 5/8 (`2.5` beats/bar) snaps Bar 2 (`2.44`) to `2.5`
          controller.transport.setTimeSignature('5/8', emitIntent: false);
          controller.updateSourceCode(
            'bpm: 120\nmeter: 5/8\nlead = PolySynth()\n#s 2bars { lead [C4 _ E4 _ G4] }\nsong { #s }\n',
          );
          expect(
            controller.arranger.snapBeatToGrid(2.44, magneticSnapEnabled: true),
            closeTo(2.5, 1e-6),
          );

          // C. Mid-song `meter 1: 4/4  3: 7/8  5: 5/8` + mounted TimelineGridPainter & MeterAwareTimelineRulerPainter
          controller.transport.setTimeSignature('4/4', emitIntent: false);
          controller.updateSourceCode(_kMidSongOddMeterScript);
          controller.setLoopRegion(8.0, 3.5); // Bar 3.1 .. 4.1 in 7/8!
          controller.upsertMarker(11.5, 'BarFour78');
          controller.activeOpenCommentThreadId =
              controller.store.arrangementSlice?.markers.last.id.value
                  .toString();

          await tester.pumpWidget(
            TonaLiveStudioApp(
              controller: controller,
              initialShowCodeEditor: false,
            ),
          );
          await tester.pumpAndSettle();

          // Bar 4 downbeat is 11.5 (`8.0 + 3.5`), Bar 5 is 15.0, Bar 6 (`5/8`) is 17.5!
          expect(
            controller.arranger.snapBeatToGrid(
              11.44,
              magneticSnapEnabled: true,
            ),
            closeTo(11.5, 1e-6),
          );
          expect(
            controller.arranger.snapBeatToGrid(
              17.46,
              magneticSnapEnabled: true,
            ),
            closeTo(17.5, 1e-6),
          );

          // Loop brace formatter honors mid-song `7/8`: `[8.0 .. 11.5]` -> `'3–4'`
          expect(find.text('3–4'), findsOneWidget);
          // CueMarkerData.barNumber at beat `11.5` reports Bar 4 (not `(11.5 / 4).floor() + 1 == 3`!)
          const markerAt115 = CueMarkerData(
            id: 'm_bar4',
            beat: 11.5,
            label: 'BarFour78',
            timeSignature: '4/4',
            meterChanges: <({int bar, int numerator, int denominator})>[
              (bar: 1, numerator: 4, denominator: 4),
              (bar: 3, numerator: 7, denominator: 8),
            ],
          );
          expect(markerAt115.barNumber, equals(4));

          // TimelineGridPainter draws every odd barline (`3.5, 7.0, 10.5, 14.0, 17.5` in 7/8 & `8.0, 11.5, 15.0, 17.5` mid-song)
          final oddGridPainter = TimelineGridPainter(
            scrollStartBeat: 0.0,
            pxPerBeat: 60.0,
            totalBeats: 24.0,
            finestSubdivision: TimelineSubdivision.oneBeat,
            beatsPerBar: 3.5,
            timeSignature: '7/8',
          );
          final gridBeats =
              oddGridPainter
                  .computeVisibleGridLines(const Size(1200.0, 64.0))
                  .where((l) => l.level <= 1)
                  .map((l) => l.beat)
                  .toList();
          expect(gridBeats, containsAll(<double>[0.0, 3.5, 7.0, 10.5, 17.5]));

          // MeterAwareTimelineRulerPainter at pxPerBeat = 100.0 in 7/8 emits all 6 interior `/8` pulse labels (`1.2`..`1.7`)
          const oddRuler = MeterAwareTimelineRulerPainter(
            scrollStartBeat: 0.0,
            pxPerBeat: 100.0,
            totalBeats: 14.0,
            currentBeat: 0.0,
            finestSubdivision: TimelineSubdivision.oneQuarter,
            beatsPerBar: 3.5,
            timeSignature: '7/8',
          );
          final bar1PulseLabels =
              oddRuler
                  .computeSubBeatTicks(const Size(800.0, 30.0))
                  .where((t) => t.beat < 3.5 && t.label != null)
                  .map((t) => t.label!)
                  .toList();
          expect(
            bar1PulseLabels,
            equals(<String>['1.2', '1.3', '1.4', '1.5', '1.6', '1.7']),
          );

          // D. Mounted `TimelineGridPainter` static-context snapshot + `shouldRepaint` + `Meta+3` triplet + mid-song `meter` + `Meta+1`/`Meta+2` grid stepping!
          controller.arranger.setPxPerBeat(60.0);
          await tester.pumpAndSettle();
          final mountedGridPaintFinder = find.byWidgetPredicate(
            (Widget w) => w is CustomPaint && w.painter is TimelineGridPainter,
          );
          expect(mountedGridPaintFinder, findsWidgets);
          final painterBeforeTriplet =
              tester.widget<CustomPaint>(mountedGridPaintFinder.first).painter!
                  as TimelineGridPainter;
          expect(painterBeforeTriplet.effectiveTripletGrid, isFalse);
          final linesBeforeTriplet =
              painterBeforeTriplet
                  .computeVisibleGridLines(const Size(1200.0, 64.0))
                  .map((l) => l.beat)
                  .toList();

          // Toggle Triplet Grid (`Meta+3` / `toggleTripletGridMode()`): snaps `0.31` to `1/3` (`1/8T`) and repaints mounted `TimelineGridPainter`!
          expect(controller.tripletGridEnabled, isFalse);
          await tester.sendKeyDownEvent(LogicalKeyboardKey.meta);
          await tester.sendKeyDownEvent(LogicalKeyboardKey.digit3);
          await tester.sendKeyUpEvent(LogicalKeyboardKey.digit3);
          await tester.sendKeyUpEvent(LogicalKeyboardKey.meta);
          await tester.pumpAndSettle();
          expect(controller.tripletGridEnabled, isTrue);
          final painterAfterTriplet =
              tester.widget<CustomPaint>(mountedGridPaintFinder.first).painter!
                  as TimelineGridPainter;
          expect(painterAfterTriplet.effectiveTripletGrid, isTrue);
          expect(
            painterAfterTriplet.shouldRepaint(painterBeforeTriplet),
            isTrue,
            reason:
                'Mounted TimelineGridPainter must snapshot context so shouldRepaint(oldPainter) == true on Meta+3',
          );
          final linesAfterTriplet =
              painterAfterTriplet
                  .computeVisibleGridLines(const Size(1200.0, 64.0))
                  .map((l) => l.beat)
                  .toList();
          expect(linesAfterTriplet, isNot(equals(linesBeforeTriplet)));
          expect(
            linesAfterTriplet.any((b) => (b - (1.0 / 3.0)).abs() < 1e-4),
            isTrue,
          );
          expect(
            controller.arranger.snapBeatToGrid(0.31, magneticSnapEnabled: true),
            closeTo(1.0 / 3.0, 1e-6),
          );
          expect(
            TimelineSubdivision.forPxPerBeat(60.0, triplet: true),
            equals(TimelineSubdivision.oneEighthTriplet),
          );
          expect(
            TimelineSubdivision.forPxPerBeat(100.0, triplet: true),
            equals(TimelineSubdivision.oneSixteenthTriplet),
          );

          // Toggle `Meta+3` off -> straight grid, then edit mid-song `meter` schedule and verify mounted `TimelineGridPainter` repaints & updates barlines!
          await tester.sendKeyDownEvent(LogicalKeyboardKey.meta);
          await tester.sendKeyDownEvent(LogicalKeyboardKey.digit3);
          await tester.sendKeyUpEvent(LogicalKeyboardKey.digit3);
          await tester.sendKeyUpEvent(LogicalKeyboardKey.meta);
          await tester.pumpAndSettle();
          expect(controller.tripletGridEnabled, isFalse);

          final painterBeforeMeterEdit =
              tester.widget<CustomPaint>(mountedGridPaintFinder.first).painter!
                  as TimelineGridPainter;
          controller.updateSourceCode(
            'bpm: 120\nmeter: 4/4\nlead = PolySynth()\n#intro 2bars { lead [C4 _ E4 _] }\n'
            'song {\n  #intro\n  meter 1: 4/4  2: 5/8  4: 7/8\n}\n',
          );
          await tester.pumpAndSettle();
          final painterAfterMeterEdit =
              tester.widget<CustomPaint>(mountedGridPaintFinder.first).painter!
                  as TimelineGridPainter;
          expect(
            painterAfterMeterEdit.shouldRepaint(painterBeforeMeterEdit),
            isTrue,
            reason:
                'Mounted TimelineGridPainter must return shouldRepaint == true after mid-song meter edit',
          );
          final barlinesAfterMeterEdit =
              painterAfterMeterEdit
                  .computeVisibleGridLines(const Size(1200.0, 64.0))
                  .where((l) => l.level <= 1)
                  .map((l) => l.beat)
                  .toList();
          // Bar 1 = 0.0 (4/4 -> 4.0b), Bar 2 = 4.0 (5/8 -> 2.5b), Bar 3 = 6.5 (5/8 -> 2.5b), Bar 4 = 9.0 (7/8 -> 3.5b), Bar 5 = 12.5!
          expect(
            barlinesAfterMeterEdit,
            containsAll(<double>[0.0, 4.0, 6.5, 9.0, 12.5]),
          );

          // E. `Meta+2` (`widenGrid`) and `Meta+1` (`narrowGrid`) step `gridSubdivisionOverride` across `2 bars` / `1/8` / `1/32` / `1/64`!
          controller.updateSourceCode(
            'bpm: 120\nmeter: 4/4\nlead = PolySynth()\n#intro 4bars { lead [C4 _ E4 _] }\nsong { #intro }\n',
          );
          controller.arranger.setPxPerBeat(28.0); // Adaptive base = `oneBar`
          controller.arranger.setGridSubdivisionOverride(null);
          await tester.pumpAndSettle();
          expect(controller.arranger.gridSubdivisionOverride, isNull);

          Future<void> pressGridStep({required bool narrower}) async {
            final digit =
                narrower
                    ? LogicalKeyboardKey.digit1
                    : LogicalKeyboardKey.digit2;
            await tester.sendKeyDownEvent(LogicalKeyboardKey.meta);
            await tester.sendKeyDownEvent(digit);
            await tester.sendKeyUpEvent(digit);
            await tester.sendKeyUpEvent(LogicalKeyboardKey.meta);
            await tester.pumpAndSettle();
          }

          final painterAtOneBar =
              tester.widget<CustomPaint>(mountedGridPaintFinder.first).painter!
                  as TimelineGridPainter;
          await pressGridStep(narrower: false); // `oneBar` -> `twoBars`
          expect(
            controller.arranger.gridSubdivisionOverride,
            equals(TimelineSubdivision.twoBars),
          );
          final painterAtTwoBars =
              tester.widget<CustomPaint>(mountedGridPaintFinder.first).painter!
                  as TimelineGridPainter;
          expect(painterAtTwoBars.shouldRepaint(painterAtOneBar), isTrue);
          final twoBarLines =
              painterAtTwoBars
                  .computeVisibleGridLines(const Size(600.0, 64.0))
                  .map((l) => l.beat)
                  .toList();
          expect(twoBarLines, containsAll(<double>[0.0, 8.0, 16.0]));
          expect(twoBarLines.contains(4.0), isFalse);

          // Step narrower: `twoBars` -> `oneBar` -> `oneBeat` -> `oneEighth` (`1/8`)
          await pressGridStep(narrower: true);
          await pressGridStep(narrower: true);
          await pressGridStep(narrower: true);
          expect(
            controller.arranger.gridSubdivisionOverride,
            equals(TimelineSubdivision.oneEighth),
          );
          final painterAtEighth =
              tester.widget<CustomPaint>(mountedGridPaintFinder.first).painter!
                  as TimelineGridPainter;
          expect(painterAtEighth.shouldRepaint(painterAtTwoBars), isTrue);
          expect(
            painterAtEighth
                .computeVisibleGridLines(const Size(600.0, 64.0))
                .any((l) => (l.beat - 0.5).abs() < 1e-4),
            isTrue,
          );

          // Step narrower: `oneEighth` -> `oneQuarter` (`1/4` [16th]) -> `oneThirtySecond` (`1/32`)
          await pressGridStep(narrower: true);
          await pressGridStep(narrower: true);
          expect(
            controller.arranger.gridSubdivisionOverride,
            equals(TimelineSubdivision.oneThirtySecond),
          );
          final painterAt32nd =
              tester.widget<CustomPaint>(mountedGridPaintFinder.first).painter!
                  as TimelineGridPainter;
          expect(painterAt32nd.shouldRepaint(painterAtEighth), isTrue);
          expect(
            painterAt32nd
                .computeVisibleGridLines(const Size(600.0, 64.0))
                .any((l) => (l.beat - 0.125).abs() < 1e-4),
            isTrue,
          );

          // Step narrower: `oneThirtySecond` -> `oneSixtyFourth` (`1/64`)
          await pressGridStep(narrower: true);
          expect(
            controller.arranger.gridSubdivisionOverride,
            equals(TimelineSubdivision.oneSixtyFourth),
          );
          final painterAt64th =
              tester.widget<CustomPaint>(mountedGridPaintFinder.first).painter!
                  as TimelineGridPainter;
          expect(painterAt64th.shouldRepaint(painterAt32nd), isTrue);
          expect(
            painterAt64th
                .computeVisibleGridLines(const Size(600.0, 64.0))
                .any((l) => (l.beat - 0.0625).abs() < 1e-4),
            isTrue,
          );
        },
      );

      testWidgets(
        '3. [P1-1] Cmd+L loops selected clips, loop brace snaps to grid, Alt+right-trim stretches clips, Alt+Shift slips (audio >= 0) while Alt+drag duplicates, and fade handles track true apex up to 100%',
        (WidgetTester tester) async {
          _configureDesktopViewport(tester);
          final controller = await _createInitializedController(
            script:
                'bpm: 120\nmeter: 4/4\nlead = PolySynth()\nvox = Audio("audio/vox.wav")\n'
                '#motif 1bar {\n'
                '    lead [C4 ~ ~ ~  _ _ _ _  E4 ~ ~ ~  ~ ~ _ _]\n'
                '}\n'
                'song {\n'
                '    lead 2 #motif dur: 1bar name: "midi_stretch_clip"\n'
                '    vox 3 "audio/vox.wav" dur: 1bar from: 1beat name: "audio_vox_clip"\n'
                '}\n',
          );
          addTearDown(controller.dispose);

          await tester.pumpWidget(
            TonaLiveStudioApp(
              controller: controller,
              initialShowCodeEditor: false,
            ),
          );
          await tester.pumpAndSettle();

          // Confirm `midi_stretch_clip` is a real `.vs` clip derived from Rust SSOT with NO synthetic `insertClipBlock` NoteEntry injection!
          final initialMidiClip = controller.arranger.findClipBlock(
            'midi_stretch_clip',
          );
          expect(initialMidiClip, isNotNull);
          expect(initialMidiClip!.notes, anyOf(isNull, isEmpty));
          final preStretchProj = resolveMelodicClipSequenceProjection(
            controller,
            initialMidiClip,
          );
          expect(preStretchProj, isNotNull);
          expect(preStretchProj!.notes, hasLength(2));
          expect(preStretchProj.notes[0].start.value, closeTo(0.0, 1e-3));
          expect(preStretchProj.notes[0].duration.value, closeTo(1.0, 1e-3));
          expect(preStretchProj.notes[1].start.value, closeTo(2.0, 1e-3));
          expect(preStretchProj.notes[1].duration.value, closeTo(1.5, 1e-3));

          // A. Select both clips (`[4.0 .. 12.0]`) and press `Meta+L`: sets loop to `4.0..12.0` + enables loop; second `Meta+L` turns loop off!
          controller.setSelectedArrangementClipIds(<String>[
            'midi_stretch_clip',
            'audio_vox_clip',
          ]);
          await tester.pump();
          await tester.sendKeyDownEvent(LogicalKeyboardKey.meta);
          await tester.sendKeyDownEvent(LogicalKeyboardKey.keyL);
          await tester.sendKeyUpEvent(LogicalKeyboardKey.keyL);
          await tester.sendKeyUpEvent(LogicalKeyboardKey.meta);
          await tester.pumpAndSettle();
          expect(controller.transport.loopEnabled, isTrue);
          expect(controller.transport.loopStartBeat, closeTo(4.0, 1e-3));
          expect(controller.transport.loopEndBeat, closeTo(12.0, 1e-3));

          await tester.sendKeyDownEvent(LogicalKeyboardKey.meta);
          await tester.sendKeyDownEvent(LogicalKeyboardKey.keyL);
          await tester.sendKeyUpEvent(LogicalKeyboardKey.keyL);
          await tester.sendKeyUpEvent(LogicalKeyboardKey.meta);
          await tester.pumpAndSettle();
          expect(controller.transport.loopEnabled, isFalse);

          // B. Grid-snapped loop brace drag: small non-integer pixel delta (`+52 px` at `28 px/beat` = `+1.857` beats) snaps cleanly to `+2.0` beats (`6.0..14.0`)!
          controller.setSelectedArrangementClipIds(const <String>[]);
          final loopBody = find.byKey(const Key('timeline_loop_brace_body'));
          expect(loopBody, findsOneWidget);
          await _dragInSteps(tester, loopBody, const Offset(52.0, 0.0));
          expect(controller.transport.loopStartBeat, closeTo(6.0, 1e-3));
          expect(controller.transport.loopEndBeat, closeTo(14.0, 1e-3));

          // C. `Alt+Drag` right trim bracket time-stretches REAL `.vs` MIDI clip (`4.0 -> 8.0` beats, persisting 2x note starts & durations to `.vs` & `lens.melodicSequences`) and Audio clip (`warp: #beats`)!
          controller.selectArrangementClip(
            'midi_stretch_clip',
            trackId: 'lead',
          );
          await tester.pumpAndSettle();
          final rightTrimMidi = find.byKey(
            const Key('clip_trim_right_midi_stretch_clip'),
          );
          await tester.sendKeyDownEvent(LogicalKeyboardKey.altLeft);
          await _dragInSteps(tester, rightTrimMidi, const Offset(112.0, 0.0));
          await tester.sendKeyUpEvent(LogicalKeyboardKey.altLeft);
          await tester.pumpAndSettle();

          final stretchedMidi =
              controller.arranger.findClipBlock('midi_stretch_clip')!;
          expect(stretchedMidi.durationBeats, closeTo(8.0, 1e-2));
          expect(stretchedMidi.notes![0].start.value, closeTo(0.0, 1e-2));
          expect(stretchedMidi.notes![0].duration.value, closeTo(2.0, 1e-2));
          expect(stretchedMidi.notes![1].start.value, closeTo(4.0, 1e-2));
          expect(stretchedMidi.notes![1].duration.value, closeTo(3.0, 1e-2));

          // Verify `.vs` `sourceCode` AND `lens.melodicSequences` persisted the stretched 2x note positions & durations even after a fresh `syncFromRustMetadata`!
          expect(controller.sourceCode, contains('C4:8'));
          expect(controller.sourceCode, contains('E4:12'));
          final persistedSeq = controller.lens.melodicSequences.singleWhere(
            (s) => s.instrumentId == 'lead',
          );
          expect(persistedSeq.steps.length, greaterThanOrEqualTo(28));
          expect(persistedSeq.steps[0].pitches.single.midi, equals(60));
          expect(
            persistedSeq.steps[0].pitches.single.effectiveDuration(
                  persistedSeq.steps[0].durationSteps,
                ) *
                persistedSeq.stepDurationBeats,
            closeTo(2.0, 1e-2),
          );
          expect(persistedSeq.steps[16].pitches.single.midi, equals(64));
          expect(16 * persistedSeq.stepDurationBeats, closeTo(4.0, 1e-2));
          expect(
            persistedSeq.steps[16].pitches.single.effectiveDuration(
                  persistedSeq.steps[16].durationSteps,
                ) *
                persistedSeq.stepDurationBeats,
            closeTo(3.0, 1e-2),
          );

          // Fresh re-sync from Rust SSOT metadata must retain both 8.0b clip length and 2x stretched melodic sequence notes!
          controller.updateSourceCode(controller.sourceCode);
          await tester.pumpAndSettle();
          final resyncedMidi =
              controller.arranger.findClipBlock('midi_stretch_clip')!;
          expect(resyncedMidi.durationBeats, closeTo(8.0, 1e-2));
          final postSyncProj =
              resolveMelodicClipSequenceProjection(controller, resyncedMidi)!;
          expect(postSyncProj.notes, hasLength(2));
          expect(postSyncProj.notes[0].start.value, closeTo(0.0, 1e-2));
          expect(postSyncProj.notes[0].duration.value, closeTo(2.0, 1e-2));
          expect(postSyncProj.notes[1].start.value, closeTo(4.0, 1e-2));
          expect(postSyncProj.notes[1].duration.value, closeTo(3.0, 1e-2));

          // Seed `audio_vox_clip` clipBpm = 120.0 (or use real `.vs` audio clip derived at bar 3) and test audio `Alt+Drag` stretch!
          final audioBeforeStretch =
              controller.arranger.findClipBlock('audio_vox_clip')!;
          expect(audioBeforeStretch.isAudioClip, isTrue);
          controller.selectArrangementClip('audio_vox_clip', trackId: 'vox');
          await tester.pumpAndSettle();
          final rightTrimAudio = find.byKey(
            const Key('clip_trim_right_audio_vox_clip'),
          );
          await tester.sendKeyDownEvent(LogicalKeyboardKey.altLeft);
          await _dragInSteps(tester, rightTrimAudio, const Offset(112.0, 0.0));
          await tester.sendKeyUpEvent(LogicalKeyboardKey.altLeft);
          await tester.pumpAndSettle();

          final stretchedAudio =
              controller.arranger.findClipBlock('audio_vox_clip')!;
          expect(stretchedAudio.durationBeats, closeTo(8.0, 1e-2));
          expect(
            stretchedAudio.warpMode,
            equals(ArrangementClipWarpMode.beats),
          );
          expect(stretchedAudio.clipBpm, closeTo(60.0, 0.5));
          expect(
            controller
                .warpMarkersForClip('audio_vox_clip', clip: stretchedAudio)
                .last
                .timelineBeat,
            closeTo(8.0, 1e-2),
          );

          // D. `Alt+Shift+drag` slip-edits audio clip and clamps `slipOffsetBeats >= 0.0`; plain `Alt+drag` on body duplicates clip!
          final audioBody = find.byKey(
            const Key('clip_slip_handle_audio_vox_clip'),
          );
          final bodyStart =
              tester.getTopLeft(audioBody) + const Offset(28.0, 18.0);
          await tester.sendKeyDownEvent(LogicalKeyboardKey.altLeft);
          await tester.sendKeyDownEvent(LogicalKeyboardKey.shiftLeft);
          await _dragInSteps(
            tester,
            audioBody,
            const Offset(-300.0, 0.0),
            startAt: bodyStart,
          );
          await tester.sendKeyUpEvent(LogicalKeyboardKey.shiftLeft);
          await tester.sendKeyUpEvent(LogicalKeyboardKey.altLeft);
          await tester.pumpAndSettle();
          expect(
            controller.arranger
                .findClipBlock('audio_vox_clip')!
                .slipOffsetBeats,
            equals(0.0),
            reason: 'Audio slipOffsetBeats must clamp >= 0.0',
          );

          final voxCountBeforeDup = controller.clipsForTrack('vox').length;
          await tester.sendKeyDownEvent(LogicalKeyboardKey.altLeft);
          await _dragInSteps(
            tester,
            audioBody,
            const Offset(112.0, 0.0),
            startAt: bodyStart,
          );
          await tester.sendKeyUpEvent(LogicalKeyboardKey.altLeft);
          await tester.pumpAndSettle();
          expect(
            controller.clipsForTrack('vox').length,
            equals(voxCountBeforeDup + 1),
            reason: 'Plain Alt+drag on clip body must duplicate clip',
          );

          // E. True-apex fade handle & unclamped (> 45%) painted fade curve!
          controller.selectArrangementClip(
            'midi_stretch_clip',
            trackId: 'lead',
          );
          await tester.pumpAndSettle();
          final clipCardRect = tester.getRect(
            find.byKey(const Key('arrangement_clip_midi_stretch_clip')),
          );
          final fadeInHandle = find.byKey(
            const Key('clip_fade_in_midi_stretch_clip'),
          );
          // Drag fade-in by +75% of the 8-beat clip width (`+6.0` beats -> `0.75 * clipW`)!
          await _dragInSteps(
            tester,
            fadeInHandle,
            Offset(clipCardRect.width * 0.75, 0.0),
          );
          final fadedClip =
              controller.arranger.findClipBlock('midi_stretch_clip')!;
          expect(fadedClip.fadeInBeats, closeTo(6.0, 0.4));
          final updatedHandleCenter = tester.getCenter(fadeInHandle);
          final expectedApexX =
              clipCardRect.left +
              (fadedClip.fadeInBeats / fadedClip.lengthBeats) *
                  clipCardRect.width;
          expect(
            updatedHandleCenter.dx,
            closeTo(expectedApexX, 2.5),
            reason: 'Fade-in handle must track true fade apex beyond 45%',
          );

          // Verify painter rasterizes the fade curve past x = 0.60 * width (impossible under old 0.45 cap)!
          final recorder = ui.PictureRecorder();
          final canvas = Canvas(recorder);
          const paintSize = Size(200.0, 60.0);
          const painter = ArrangementClipWaveformAndCurvePainter(
            color: Color(0xFF38BDF8),
            clip: ArrangementClipBlock(
              clipId: 'fade_raster_probe',
              trackId: 'lead',
              startBeat: 0.0,
              lengthBeats: 8.0,
              fadeInBeats: 6.4, // 80% of clip width = x=160 px!
              label: 'Probe',
            ),
            notes: <NoteEntry>[],
            pxPerBeat: 25.0,
            showAutomationOverlay: false,
          );
          painter.paint(canvas, paintSize);
          final picture = recorder.endRecording();
          final byteData =
              (await tester.runAsync(() async {
                final img = await picture.toImage(200, 60);
                final data = await img.toByteData(
                  format: ui.ImageByteFormat.rawRgba,
                );
                img.dispose();
                picture.dispose();
                return data;
              }))!;
          // Scan column x = 140 (`70%` > old `45%` = `90 px`!) for non-transparent curve stroke pixels!
          int nonZeroAlphaAtX140 = 0;
          for (int y = 0; y < 60; y++) {
            final alpha = byteData.getUint8((y * 200 + 140) * 4 + 3);
            if (alpha > 0) nonZeroAlphaAtX140++;
          }
          expect(
            nonZeroAlphaAtX140,
            greaterThan(0),
            reason:
                '80% fade-in curve must paint strokes through x=140/200 (70%), proving 0.45 cap is removed',
          );
        },
      );

      testWidgets(
        '4. [P1-4 & P1-5] Track Header inline volume bar maps [-60, +6] dB (-inf below -59.5 dB) without jumping to -36 dB, and Rename dialog autofocuses input',
        (WidgetTester tester) async {
          _configureDesktopViewport(tester);
          final controller = await _createInitializedController();
          addTearDown(controller.dispose);

          final firstTrackId = controller.arrangementTrackStrips.first.trackId;
          controller.updateTrackVolumeLive(firstTrackId, -48.0);
          controller.updateTrackVolume(firstTrackId, -48.0);

          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: SizedBox(
                  width: 240.0,
                  height: 400.0,
                  child: ListenableBuilder(
                    listenable: controller,
                    builder:
                        (BuildContext ctx, _) => TrackHeaderColumn(
                          tracks: controller.arrangementTrackStrips,
                          selectedIndex: 0,
                          expandedTrackId: null,
                          onToggleMute: controller.toggleTrackMute,
                          onToggleSolo: controller.toggleTrackSolo,
                          onToggleAutomation:
                              controller.toggleTrackAutomationSubLane,
                          controller: controller,
                        ),
                  ),
                ),
              ),
            ),
          );
          await tester.pumpAndSettle();

          expect(
            TimelineIntegratedTrackHeader.formatCompactTrackDb(-48.0),
            equals('-48.0dB'),
          );
          expect(
            TimelineIntegratedTrackHeader.formatCompactTrackDb(-60.0),
            equals('-infdB'),
          );

          final volBar = find.byKey(
            Key('track_header_volume_bar_$firstTrackId'),
          );
          expect(volBar, findsOneWidget);
          final barRect = tester.getRect(volBar);

          // Tap at the exact `-48.0 dB` fraction `((-48 - (-60)) / 66) = 12/66` -> stays `-48.0 dB` (no jump to `-36.0 dB`!)
          final xAtMinus48 = barRect.left + barRect.width * (12.0 / 66.0);
          await tester.tapAt(Offset(xAtMinus48, barRect.center.dy));
          await tester.pumpAndSettle();
          final volAfterTap =
              controller.arrangementTrackStrips
                  .firstWhere((s) => s.trackId == firstTrackId)
                  .volumeDb;
          expect(volAfterTap, closeTo(-48.0, 0.5));

          // Advance past kDoubleTapTimeout (300ms) so the second tap does not fire onDoubleTap (_resetTrackGain)!
          await tester.pump(const Duration(milliseconds: 400));

          // Tap left edge (`dx = 0`) -> `-60.0 dB` (`-infdB`)
          await tester.tapAt(Offset(barRect.left + 0.5, barRect.center.dy));
          await tester.pumpAndSettle();
          final volAtMin =
              controller.arrangementTrackStrips
                  .firstWhere((s) => s.trackId == firstTrackId)
                  .volumeDb;
          expect(volAtMin, lessThan(-59.0));

          // Open Track Rename dialog via secondary-tap context menu -> input_rename_track is autofocused!
          final titleBadge = find.byKey(
            Key('track_header_title_badge_$firstTrackId'),
          );
          final g = await tester.startGesture(
            tester.getCenter(titleBadge),
            kind: ui.PointerDeviceKind.mouse,
            buttons: kSecondaryMouseButton,
          );
          await g.up();
          await tester.pumpAndSettle();
          final renameMenuItem = find.byKey(
            const Key('track_ctx_menu_badge_rename'),
          );
          expect(renameMenuItem, findsOneWidget);
          await tester.tap(renameMenuItem);
          await tester.pumpAndSettle();
          final renameInput = find.byKey(const Key('input_rename_track'));
          expect(renameInput, findsOneWidget);
          final editable = tester.widget<EditableText>(
            find.descendant(
              of: renameInput,
              matching: find.byType(EditableText),
            ),
          );
          expect(editable.autofocus, isTrue);
          expect(editable.focusNode.hasFocus, isTrue);
        },
      );
    },
  );
}
