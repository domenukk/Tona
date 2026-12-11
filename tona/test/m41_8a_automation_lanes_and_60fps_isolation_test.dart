import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:tona/src/core/bridge/tona_rust_bridge.dart';
import 'package:tona/src/core/models/studio_models.dart';
import 'package:tona/src/core/protocol/studio_protocol.g.dart';
import 'package:tona/src/features/preferences/theme_manager.dart';
import 'package:tona/src/features/studio/automation_lanes_view.dart';
import 'package:tona/src/features/studio/device_modulator_slot_bar.dart';
import 'package:tona/src/features/studio/live_studio_app_shell.dart';

import 'test_font_loader.dart';

const String _kM418aBaseScript = '''
bpm: 120
root: C3
scale: #minor

kick = Drum(#kick)
sub = Sub(cutoff: 420hz, res: 0.25)
lead = PolySynth(waveform: #saw, cutoff: 1200hz, res: 0.30).delay(time: 0.25, feedback: 0.40, mix: 0.30)

mix {
    kick   0db
    sub    -1db
    lead   0db
    master 0db
}

#main 4bars {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    sub  [C2 _ _ C2  Eb2 _ F2 _  C2 _ _ C2  G1 _ Bb1 _]
    lead [C4 Eb4 G4 Bb4  C5 _ G4 _  F4 Ab4 C5 _  G4 _ Eb4 _]
}

song {
    1 #main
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

Future<TonaStudioController> _createController(
  String tag, {
  String script = _kM418aBaseScript,
}) async {
  final dir = Directory.systemTemp.createTempSync('tona_m41_8a_${tag}_');
  addTearDown(() {
    if (dir.existsSync()) {
      dir.deleteSync(recursive: true);
    }
  });
  final controller = TonaStudioController(
    bridge: TonaRustBridge.open(storageDirPath: dir.path),
    initialIsPlaying: false,
    initialScript: script,
  );
  addTearDown(controller.dispose);
  await controller.initialize(
    startTelemetryLoop: false,
    restoreFromDisk: false,
  );
  controller.loadScript(script, quantized: false, isProjectSwitch: true);
  return controller;
}

bool _hasRepaintBoundaryBetween(
  WidgetTester tester,
  Finder inner,
  Finder outer,
) {
  final RenderObject innerRender = tester.renderObject(inner);
  final RenderObject outerRender = tester.renderObject(outer);
  RenderObject? cursor = innerRender;
  while (cursor != null && !identical(cursor, outerRender)) {
    if (cursor.isRepaintBoundary) {
      return true;
    }
    cursor = cursor.parent;
  }
  return false;
}

void main() {
  setUpAll(() async {
    TestWidgetsFlutterBinding.ensureInitialized();
    await loadRealTestFonts();
  });

  group(
    'M41.8a — Automation Lanes SPEC Curves, Marquee/Snap/Focus & 60-FPS Isolation',
    () {
      testWidgets(
        '1. Valid SPEC curve chips only (#smooth/#lin/#exp/#step, 0 #log) & midpoint curve drag persists via set_automation_curve across reload and undo',
        (WidgetTester tester) async {
          await _configureViewport(tester, const Size(1280, 760));
          final controller = await _createController(
            'curves_reload_undo',
            script: '''bpm: 120
lead = PolySynth(waveform: #saw, cutoff: 1200hz)
#main 4bars {
  lead [C4 Eb4 G4 Bb4]
}
song {
  1 #main
  lead.cutoff  1: 400hz #smooth  3: 3200hz #smooth
}
''',
          );
          controller.selectInstrument('lead');
          final trayKey = GlobalKey<BottomDetailTrayState>();

          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: SizedBox(
                  width: 1200,
                  height: 360,
                  child: BottomDetailTray(
                    key: trayKey,
                    controller: controller,
                    initialTab: BottomDetailTab.automation,
                  ),
                ),
              ),
            ),
          );
          await tester.pumpAndSettle();

          // Only the 4 valid SPEC curve tags exist; invalid #log chip is removed
          for (final validTag in const <String>[
            '#smooth',
            '#lin',
            '#exp',
            '#step',
          ]) {
            expect(
              find.byKey(ValueKey<String>('curve_type_chip_0_$validTag')),
              findsOneWidget,
              reason: 'Expected valid SPEC curve chip $validTag',
            );
          }
          expect(
            find.byKey(const ValueKey<String>('curve_type_chip_0_#log')),
            findsNothing,
          );
          expect(find.text('Log'), findsNothing);

          // Drag midpoint_handle_0_0 upward -> maps to #exp and persists via set_automation_curve
          final beforeDragEvents = controller.studioEventLog.length;
          final midHandle0 = find.byKey(
            const ValueKey<String>('midpoint_handle_0_0'),
          );
          expect(midHandle0, findsOneWidget);
          await tester.drag(midHandle0, const Offset(0.0, -52.0));
          await tester.pumpAndSettle();

          final curveEvents =
              controller.studioEventLog
                  .skip(beforeDragEvents)
                  .where(
                    (Map<String, Object?> e) =>
                        e['event_kind'] == 'set_automation_curve',
                  )
                  .toList();
          expect(curveEvents.length, equals(1));
          expect(curveEvents.single['curve_type'], equals('#exp'));
          expect(controller.sourceCode, contains('#exp'));
          expect(
            controller.lens.diagnostics.where((d) => d.severity == 'error'),
            isEmpty,
          );

          // Drag midpoint_handle_0_0 downward -> maps to #lin and persists via set_automation_curve
          await tester.drag(
            find.byKey(const ValueKey<String>('midpoint_handle_0_0')),
            const Offset(0.0, 96.0),
          );
          await tester.pumpAndSettle();
          expect(controller.sourceCode, contains('#lin'));

          // Undo once -> reverts #lin back to #exp in both sourceCode and mounted AutomationLanesView!
          controller.dispatchStudioEvent(const <String, Object?>{
            'event_kind': 'jj_undo',
          });
          await tester.pumpAndSettle();
          expect(controller.sourceCode, contains('#exp'));
          final afterUndoView = tester.widget<AutomationLanesView>(
            find.byType(AutomationLanesView),
          );
          expect(
            afterUndoView.lanes.first.points.first.curveType,
            equals('#exp'),
          );

          // Reload saved script into a fresh controller/session -> #exp survives reload!
          final savedCode = controller.sourceCode;
          controller.loadScript(
            savedCode,
            quantized: false,
            isProjectSwitch: true,
          );
          controller.selectInstrument('lead');
          await tester.pumpAndSettle();
          if (find.byType(AutomationLanesView).evaluate().isEmpty) {
            await tester.tap(find.byKey(BottomDetailTrayKeys.tabAutomation));
            await tester.pumpAndSettle();
          }
          final reloadedView = tester.widget<AutomationLanesView>(
            find.byType(AutomationLanesView),
          );
          expect(
            reloadedView.lanes.first.points.first.curveType,
            equals('#exp'),
          );
        },
      );

      testWidgets(
        '2. Magnetic horizontal beat-grid snapping snaps point drags to beat grid while Shift bypasses snap for micro-timing',
        (WidgetTester tester) async {
          await _configureViewport(tester, const Size(1280, 760));
          final List<StudioIntentMoveAutomationPoint> moves =
              <StudioIntentMoveAutomationPoint>[];
          final lane = AutomationLaneData(
            laneId: 0,
            parameterPath: 'lead.cutoff',
            unit: TonaUnit.hz,
            minValue: 20.0,
            maxValue: 20000.0,
            defaultValue: 1200.0,
            points: <AutomationPointData>[
              const AutomationPointData(beat: 0.0, value: 400.0),
              const AutomationPointData(beat: 4.0, value: 1600.0),
              const AutomationPointData(beat: 16.0, value: 4000.0),
            ],
          );

          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: SizedBox(
                  width: 820,
                  height: 240,
                  child: AutomationLanesView(
                    trackId: const TrackId(1),
                    totalTimelineBeats: 16.0,
                    snapGridBeats: 1.0,
                    lanes: <AutomationLaneData>[lane],
                    onIntent: (StudioIntent intent) {
                      if (intent is StudioIntentMoveAutomationPoint) {
                        moves.add(intent);
                      }
                    },
                  ),
                ),
              ),
            ),
          );
          await tester.pumpAndSettle();

          // Usable width = 800 px over 16 beats = 50 px/beat.
          // Dragging point 1 (beat 4.0) right by +86 px (~+1.36 beats past pan slop -> raw beat ~5.36) -> snaps magnetically to 5.0!
          final pt1 = find.byKey(const ValueKey<String>('point_handle_0_1'));
          await tester.drag(pt1, const Offset(86.0, 0.0));
          await tester.pumpAndSettle();
          expect(moves, isNotEmpty);
          expect(moves.last.newPosition.value, closeTo(5.0, 1e-6));

          // Hold Shift and drag right by +86 px -> raw beat ~6.36 -> bypasses snap (off-grid micro-timing)!
          moves.clear();
          await tester.sendKeyDownEvent(LogicalKeyboardKey.shiftLeft);
          await tester.drag(
            find.byKey(const ValueKey<String>('point_handle_0_1')),
            const Offset(86.0, 0.0),
          );
          await tester.sendKeyUpEvent(LogicalKeyboardKey.shiftLeft);
          await tester.pumpAndSettle();
          expect(moves, isNotEmpty);
          final offGridBeat = moves.last.newPosition.value;
          expect(offGridBeat, greaterThan(6.15));
          expect(offGridBeat, lessThan(6.60));

          // Empty lane (`lane.points.isEmpty`) returns KeyEventResult.ignored for Ctrl+A and Delete so parent Focus receives them
          int parentCtrlACount = 0;
          int parentDeleteCount = 0;
          final emptyLane = AutomationLaneData(
            laneId: 0,
            parameterPath: 'lead.cutoff',
            unit: TonaUnit.hz,
            points: <AutomationPointData>[],
          );
          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: Focus(
                  onKeyEvent: (FocusNode _, KeyEvent event) {
                    if (event is KeyDownEvent &&
                        event.logicalKey == LogicalKeyboardKey.keyA &&
                        HardwareKeyboard.instance.isControlPressed) {
                      parentCtrlACount++;
                      return KeyEventResult.handled;
                    }
                    if (event is KeyDownEvent &&
                        event.logicalKey == LogicalKeyboardKey.delete) {
                      parentDeleteCount++;
                      return KeyEventResult.handled;
                    }
                    return KeyEventResult.ignored;
                  },
                  child: SizedBox(
                    width: 820,
                    height: 240,
                    child: AutomationLanesView(
                      trackId: const TrackId(1),
                      lanes: <AutomationLaneData>[emptyLane],
                    ),
                  ),
                ),
              ),
            ),
          );
          await tester.pumpAndSettle();
          await tester.tap(
            find.byKey(const ValueKey<String>('automation_canvas_0')),
          );
          await tester.pumpAndSettle();
          expect(
            FocusManager.instance.primaryFocus?.debugLabel,
            equals('automation_lanes_focus'),
          );

          await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
          await tester.sendKeyEvent(LogicalKeyboardKey.keyA);
          await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
          await tester.pumpAndSettle();
          expect(parentCtrlACount, equals(1));

          await tester.sendKeyEvent(LogicalKeyboardKey.delete);
          await tester.pumpAndSettle();
          expect(parentDeleteCount, equals(1));
        },
      );

      testWidgets(
        '3. Empty-space marquee selection, Shift+Click multi-select, & synced - Delete remove exact selected points in 1 undo step',
        (WidgetTester tester) async {
          await _configureViewport(tester, const Size(1280, 760));
          final controller = await _createController(
            'marquee_synced_delete',
            script: '''bpm: 120
lead = PolySynth(waveform: #saw, cutoff: 1200hz)
#main 4bars {
  lead [C4 Eb4 G4 Bb4]
}
song {
  1 #main
  lead.cutoff  1: 300hz  2: 900hz  3: 2400hz  4: 6000hz
}
''',
          );
          controller.selectInstrument('lead');

          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: SizedBox(
                  width: 1000,
                  height: 320,
                  child: BottomDetailTray(
                    controller: controller,
                    initialTab: BottomDetailTab.automation,
                  ),
                ),
              ),
            ),
          );
          await tester.pumpAndSettle();

          // 4 points at beats [0.0, 4.0, 8.0, 12.0]
          for (int i = 0; i < 4; i++) {
            expect(
              find.byKey(ValueKey<String>('point_handle_0_$i')),
              findsOneWidget,
            );
          }

          // Empty-space marquee drag covering middle points 1 (beat 4) and 2 (beat 8), excluding 0 and 3
          final canvasRect = tester.getRect(
            find.byKey(const ValueKey<String>('automation_canvas_0')),
          );
          final p1Center = tester.getCenter(
            find.byKey(const ValueKey<String>('point_handle_0_1')),
          );
          final p2Center = tester.getCenter(
            find.byKey(const ValueKey<String>('point_handle_0_2')),
          );
          final marqueeStart = Offset(p1Center.dx - 24.0, canvasRect.top + 4.0);
          final marqueeEnd = Offset(
            p2Center.dx + 24.0,
            canvasRect.bottom - 4.0,
          );

          await tester.timedDragFrom(
            marqueeStart,
            marqueeEnd - marqueeStart,
            const Duration(milliseconds: 120),
          );
          await tester.pumpAndSettle();

          // Click toolbar '- Delete' -> deletes marquee-selected middle points [4.0, 8.0] (NOT last point 12.0!)
          await tester.tap(
            find.byKey(BottomDetailTrayKeys.automationDeletePointBtn),
          );
          await tester.pumpAndSettle();

          final afterDeleteView = tester.widget<AutomationLanesView>(
            find.byType(AutomationLanesView),
          );
          final remainingBeats =
              afterDeleteView.lanes.first.points
                  .map((AutomationPointData p) => p.beat)
                  .toList();
          expect(remainingBeats.length, equals(2));
          expect(remainingBeats[0], closeTo(0.0, 1e-4));
          expect(remainingBeats[1], closeTo(12.0, 1e-4));

          // 1 single Undo restores BOTH deleted middle points [4.0, 8.0]!
          controller.dispatchStudioEvent(const <String, Object?>{
            'event_kind': 'jj_undo',
          });
          await tester.pumpAndSettle();
          final restoredView = tester.widget<AutomationLanesView>(
            find.byType(AutomationLanesView),
          );
          expect(restoredView.lanes.first.points.length, equals(4));

          // Shift+Click multi-selects point 0 and point 2, then '- Delete' removes [0, 8] leaving [4, 12]!
          await tester.tap(
            find.byKey(const ValueKey<String>('point_handle_0_0')),
          );
          await tester.pumpAndSettle();
          await tester.sendKeyDownEvent(LogicalKeyboardKey.shiftLeft);
          await tester.tap(
            find.byKey(const ValueKey<String>('point_handle_0_2')),
          );
          await tester.sendKeyUpEvent(LogicalKeyboardKey.shiftLeft);
          await tester.pumpAndSettle();

          await tester.tap(
            find.byKey(BottomDetailTrayKeys.automationDeletePointBtn),
          );
          await tester.pumpAndSettle();
          final shiftDeletedView = tester.widget<AutomationLanesView>(
            find.byType(AutomationLanesView),
          );
          final shiftRemaining =
              shiftDeletedView.lanes.first.points
                  .map((AutomationPointData p) => p.beat)
                  .toList();
          expect(shiftRemaining.length, equals(2));
          expect(shiftRemaining[0], closeTo(4.0, 1e-4));
          expect(shiftRemaining[1], closeTo(12.0, 1e-4));
        },
      );

      testWidgets(
        '4. Local Focus handles Delete/Backspace & Cmd/Ctrl+A without deleting Arrangement clips, and path badge double-tap resets lane in 1 undo step',
        (WidgetTester tester) async {
          await _configureViewport(tester, const Size(1440, 900));
          final controller = await _createController(
            'focus_isolation_and_reset',
            script: '''bpm: 120
lead = PolySynth(waveform: #saw, cutoff: 1200hz)
#main 4bars {
  lead [C4 Eb4 G4 Bb4]
}
song {
  1 #main
  lead.cutoff  1: 350hz #exp  2: 1800hz #lin  3: 4800hz #step
}
''',
          );
          controller.selectInstrument('lead');
          final initialLeadClips = controller.clipsForTrack('lead');
          expect(initialLeadClips, isNotEmpty);
          controller.selectArrangementClip(
            initialLeadClips.first.clipId,
            trackId: 'lead',
          );
          expect(controller.selectedArrangementClipId, isNotNull);

          await tester.pumpWidget(
            TonaLiveStudioApp(
              controller: controller,
              initialShowCodeEditor: false,
            ),
          );
          await tester.pumpAndSettle();

          // Open Automation tab in Bottom Detail Tray via More menu
          await tester.tap(find.byKey(const Key('bottom_detail_more_menu')));
          await tester.pumpAndSettle();
          await tester.tap(find.byKey(BottomDetailTrayKeys.tabAutomation));
          await tester.pumpAndSettle();

          expect(
            tester
                .widget<AutomationLanesView>(find.byType(AutomationLanesView))
                .lanes
                .first
                .points
                .length,
            equals(3),
          );

          // Double-tap automation_lane_path_badge_0 -> resets all 3 points in 1 atomic undo step!
          final pathBadge = find.byKey(
            const ValueKey<String>('automation_lane_path_badge_0'),
          );
          await tester.tap(pathBadge);
          await tester.pump(const Duration(milliseconds: 40));
          await tester.tap(pathBadge);
          await tester.pumpAndSettle();

          final resetPts =
              tester
                  .widget<AutomationLanesView>(find.byType(AutomationLanesView))
                  .lanes
                  .first
                  .points;
          expect(resetPts.length, equals(3));
          for (final pt in resetPts) {
            expect(pt.value, closeTo(1200.0, 5.0));
            expect(pt.curveType, equals('#smooth'));
          }

          // Single Undo restores all 3 original points & curves (350hz #exp, 1800hz #lin, 4800hz #step)!
          controller.dispatchStudioEvent(const <String, Object?>{
            'event_kind': 'jj_undo',
          });
          await tester.pumpAndSettle();
          final unresetPts =
              tester
                  .widget<AutomationLanesView>(find.byType(AutomationLanesView))
                  .lanes
                  .first
                  .points;
          expect(unresetPts[0].value, closeTo(350.0, 5.0));
          expect(unresetPts[0].curveType, equals('#exp'));
          expect(unresetPts[1].curveType, equals('#lin'));

          // Tap point 1 to focus AutomationLanesView while Arrangement clip is still selected, then press Delete!
          await tester.tap(
            find.byKey(const ValueKey<String>('point_handle_0_1')),
          );
          await tester.pumpAndSettle();
          await tester.sendKeyEvent(LogicalKeyboardKey.delete);
          await tester.pumpAndSettle();

          // Point 1 was deleted, and Arrangement clip on 'lead' was NEVER deleted!
          expect(
            controller.clipsForTrack('lead').length,
            equals(initialLeadClips.length),
          );
          expect(
            tester
                .widget<AutomationLanesView>(find.byType(AutomationLanesView))
                .lanes
                .first
                .points
                .length,
            equals(2),
          );

          // Press Ctrl+A then Backspace inside AutomationLanesView -> selects all remaining points and deletes them in 1 undo step without deleting Arrangement clips!
          await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
          await tester.sendKeyEvent(LogicalKeyboardKey.keyA);
          await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
          await tester.pumpAndSettle();

          await tester.sendKeyEvent(LogicalKeyboardKey.backspace);
          await tester.pumpAndSettle();
          expect(
            controller.clipsForTrack('lead').length,
            equals(initialLeadClips.length),
          );

          // 1 Undo restores the 2 automation points cleanly!
          controller.dispatchStudioEvent(const <String, Object?>{
            'event_kind': 'jj_undo',
          });
          await tester.pumpAndSettle();
          expect(
            tester
                .widget<AutomationLanesView>(find.byType(AutomationLanesView))
                .lanes
                .first
                .points
                .length,
            equals(2),
          );

          // Select automation point 0 so _automationFocusNode holds primary focus AND has a non-empty selection,
          // then click the Arrangement clip on CenterArrangementTimeline -> releases _automationFocusNode so Delete
          // deletes the Arrangement clip while leaving both automation points untouched!
          await tester.tap(
            find.byKey(const ValueKey<String>('point_handle_0_0')),
          );
          await tester.pumpAndSettle();
          expect(
            FocusManager.instance.primaryFocus?.debugLabel,
            equals('automation_lanes_focus'),
          );

          final leadClipId = controller.clipsForTrack('lead').first.clipId;
          final leadClipCard = find.byKey(Key('arrangement_clip_$leadClipId'));
          expect(leadClipCard, findsOneWidget);
          await tester.tap(leadClipCard);
          await tester.pump(const Duration(milliseconds: 350));
          await tester.pumpAndSettle();
          expect(
            FocusManager.instance.primaryFocus?.debugLabel,
            isNot(equals('automation_lanes_focus')),
            reason:
                'Clicking an Arrangement clip outside AutomationLanesView must release _automationFocusNode',
          );

          await tester.sendKeyEvent(LogicalKeyboardKey.delete);
          await tester.pumpAndSettle();
          expect(
            controller.clipsForTrack('lead').length,
            equals(initialLeadClips.length - 1),
            reason:
                'Pressing Delete after clicking an Arrangement clip must delete that clip, not be hijacked by AutomationLanesView',
          );
          expect(
            tester
                .widget<AutomationLanesView>(find.byType(AutomationLanesView))
                .lanes
                .first
                .points
                .length,
            equals(2),
            reason:
                'Deleting the Arrangement clip must leave remaining automation points untouched',
          );
        },
      );

      testWidgets(
        '5. 60-Hz isolation: telemetryNotifier ticks trigger 0 AutomationLanesView builds, Mixer strips isolate meters in RepaintBoundary, & unmodulated knobs attach 0 telemetry listeners',
        (WidgetTester tester) async {
          await _configureViewport(tester, const Size(1440, 900));
          final controller = await _createController('sixty_fps_isolation');
          controller.selectInstrument('lead');

          // (A) Unmodulated HardwareDeviceRackStrip knobs attach ZERO telemetryNotifier listeners
          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: SizedBox(
                  width: 1200,
                  height: 240,
                  child: HardwareDeviceRackStrip(
                    controller: controller,
                    studioTheme: StudioThemeData.nordicObsidian,
                  ),
                ),
              ),
            ),
          );
          await tester.pumpAndSettle();

          expect(find.byType(ModulatedKnobRing), findsWidgets);
          expect(
            find.descendant(
              of: find.byType(HardwareDeviceRackStrip),
              matching: find.byType(
                ValueListenableBuilder<RuntimeTelemetryFrame>,
              ),
            ),
            findsNothing,
            reason:
                'Unmodulated Device Rack knobs must attach zero 60 Hz telemetryNotifier listeners',
          );

          // Add LFO modulator -> ONLY the single modulated knob subscribes to telemetryNotifier!
          await tester.tap(
            find.byKey(ModulatorSlotBarConstants.btnAddLfoKey).first,
          );
          await tester.pumpAndSettle();
          expect(
            find.descendant(
              of: find.byType(HardwareDeviceRackStrip),
              matching: find.byType(
                ValueListenableBuilder<RuntimeTelemetryFrame>,
              ),
            ),
            findsOneWidget,
            reason:
                'Only the modulated knob should subscribe to telemetryNotifier while sibling knobs stay at 0 listeners',
          );

          // (B) Mixer Console strips wrap each live meter/fader ValueListenableBuilder in a RepaintBoundary
          controller.setViewMode(StudioViewMode.mix);
          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: SizedBox(
                  width: 1280,
                  height: 760,
                  child: CenterPrimaryWorkspace(controller: controller),
                ),
              ),
            ),
          );
          await tester.pumpAndSettle();

          for (final trackName in const <String>['kick', 'sub', 'lead']) {
            final stripFinder = find.byKey(
              Key('mixer_channel_strip_$trackName'),
            );
            final faderMeterBoundary = find.byKey(
              Key('mixer_strip_meter_repaint_boundary_$trackName'),
            );
            final meterBuilder = find.descendant(
              of: find.byKey(Key('in_place_fader_$trackName')),
              matching: find.byType(
                ValueListenableBuilder<RuntimeTelemetryFrame>,
              ),
            );
            expect(stripFinder, findsOneWidget);
            expect(faderMeterBoundary, findsOneWidget);
            expect(meterBuilder, findsOneWidget);
            expect(
              _hasRepaintBoundaryBetween(tester, meterBuilder, stripFinder),
              isTrue,
              reason:
                  'Mixer strip $trackName meter/fader must be paint-isolated inside its own RepaintBoundary',
            );
          }

          // (C) BottomDetailTray Automation tab passes repaint listenable without rebuilding AutomationLanesView at 60 Hz
          int automationViewBuilds = 0;
          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: SizedBox(
                  width: 1200,
                  height: 320,
                  child: NotificationListener<LayoutChangedNotification>(
                    onNotification: (_) => false,
                    child: BottomDetailTray(
                      controller: controller,
                      initialTab: BottomDetailTab.automation,
                    ),
                  ),
                ),
              ),
            ),
          );
          await tester.pumpAndSettle();

          final Element autoViewElement = tester.element(
            find.byType(AutomationLanesView),
          );
          final AutomationLanesView initialWidgetRef =
              autoViewElement.widget as AutomationLanesView;
          expect(
            initialWidgetRef.playheadRepaint,
            same(controller.telemetryNotifier),
          );

          for (int tick = 1; tick <= 10; tick++) {
            controller.telemetryNotifier.value = RuntimeTelemetryFrame(
              isRunning: true,
              bpm: 120.0,
              currentBeat: tick * 0.25,
              loopLengthBeats: 16.0,
              activeSection: 'main',
              peakL: 0.42,
              peakR: 0.40,
              rmsL: 0.22,
              rmsR: 0.21,
              phaseCorrelation: 0.85,
              scopeSamples: const <double>[],
              spectrumBins: const <double>[],
            );
            await tester.pump(const Duration(milliseconds: 16));
            if (!identical(autoViewElement.widget, initialWidgetRef)) {
              automationViewBuilds++;
            }
          }
          expect(
            automationViewBuilds,
            equals(0),
            reason:
                '60 Hz telemetryNotifier ticks must repaint AutomationCurveCanvasPainter via Listenable without rebuilding AutomationLanesView',
          );
        },
      );

      testWidgets(
        '6. Multi-point 60-Hz timedDrag moves selected points smoothly across snapped grid steps while preserving relative spacing and vertical offsets',
        (WidgetTester tester) async {
          await _configureViewport(tester, const Size(1280, 760));
          final controller = await _createController(
            'multipoint_60hz_snapped_drag',
            script: '''bpm: 120
lead = PolySynth(waveform: #saw, cutoff: 1200hz)
#main 4bars {
  lead [C4 Eb4 G4 Bb4]
}
song {
  1 #main
  lead.cutoff  1: 300hz  2: 600hz  3: 2400hz  4: 9000hz
}
''',
          );
          controller.selectInstrument('lead');

          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: SizedBox(
                  width: 820,
                  height: 300,
                  child: BottomDetailTray(
                    controller: controller,
                    initialTab: BottomDetailTab.automation,
                  ),
                ),
              ),
            ),
          );
          await tester.pumpAndSettle();

          // Shift+Click select middle points 1 (beat 4.0, 600 Hz) and 2 (beat 8.0, 2400 Hz)
          await tester.tap(
            find.byKey(const ValueKey<String>('point_handle_0_1')),
          );
          await tester.pumpAndSettle();
          await tester.sendKeyDownEvent(LogicalKeyboardKey.shiftLeft);
          await tester.tap(
            find.byKey(const ValueKey<String>('point_handle_0_2')),
          );
          await tester.sendKeyUpEvent(LogicalKeyboardKey.shiftLeft);
          await tester.pumpAndSettle();

          for (final selectedIdx in const <int>[1, 2]) {
            final handleBox = tester.widget<Container>(
              find.descendant(
                of: find.byKey(
                  ValueKey<String>('zlt_point_handle_0_$selectedIdx'),
                ),
                matching: find.byType(Container),
              ),
            );
            final deco = handleBox.decoration! as BoxDecoration;
            expect(
              deco.color,
              isNot(
                equals(
                  (tester
                              .widget<Container>(
                                find.descendant(
                                  of: find.byKey(
                                    const ValueKey<String>(
                                      'zlt_point_handle_0_0',
                                    ),
                                  ),
                                  matching: find.byType(Container),
                                ),
                              )
                              .decoration!
                          as BoxDecoration)
                      .color,
                ),
              ),
            );
          }

          // 60-Hz timedDrag (+118 px right, -24 px up over 300ms -> ~6.5 px/frame < 0.5 * snapGridpx)
          await tester.timedDrag(
            find.byKey(const ValueKey<String>('point_handle_0_1')),
            const Offset(118.0, -24.0),
            const Duration(milliseconds: 300),
          );
          await tester.pumpAndSettle();

          final afterDragPts =
              tester
                  .widget<AutomationLanesView>(find.byType(AutomationLanesView))
                  .lanes
                  .first
                  .points;
          expect(afterDragPts.length, equals(4));
          // Unselected endpoints stay anchored at beats 0.0 and 12.0
          expect(afterDragPts[0].beat, closeTo(0.0, 1e-4));
          expect(afterDragPts[3].beat, closeTo(12.0, 1e-4));
          // Selected middle points advance smoothly across >= 2 snapped beat steps and keep exact 4-beat spacing!
          expect(afterDragPts[1].beat, greaterThanOrEqualTo(6.0 - 1e-4));
          expect(
            (afterDragPts[1].beat - afterDragPts[1].beat.roundToDouble()).abs(),
            lessThan(1e-4),
          );
          expect(
            afterDragPts[2].beat - afterDragPts[1].beat,
            closeTo(4.0, 1e-4),
          );
          // Log-Hz vertical shift preserves the 4.0x relative frequency ratio (2400 / 600 = 4.0)
          expect(afterDragPts[1].value, greaterThan(800.0));
          expect(
            afterDragPts[2].value / afterDragPts[1].value,
            closeTo(4.0, 0.08),
          );
        },
      );

      testWidgets(
        '7. Moving a baseline point on an unmaterialized lane (!hadSongLane) materializes both endpoints cleanly across reload and 1-step undo',
        (WidgetTester tester) async {
          await _configureViewport(tester, const Size(1280, 760));
          final controller = await _createController(
            'unmaterialized_move_undo',
          );
          controller.selectInstrument('lead');
          expect(
            hasSongAutomationLaneInSource(controller.sourceCode, 'lead.cutoff'),
            isFalse,
          );

          await tester.pumpWidget(
            MaterialApp(
              home: Scaffold(
                body: SizedBox(
                  width: 820,
                  height: 300,
                  child: BottomDetailTray(
                    controller: controller,
                    initialTab: BottomDetailTab.automation,
                  ),
                ),
              ),
            ),
          );
          await tester.pumpAndSettle();

          final initialPts =
              tester
                  .widget<AutomationLanesView>(find.byType(AutomationLanesView))
                  .lanes
                  .first
                  .points;
          expect(initialPts.length, equals(2));
          expect(initialPts[0].beat, closeTo(0.0, 1e-4));
          expect(initialPts[1].beat, closeTo(16.0, 1e-4));

          // Drag endpoint 1 left & upward -> must materialize BOTH endpoint 0 and moved endpoint 1 in song { ... }!
          await tester.drag(
            find.byKey(const ValueKey<String>('point_handle_0_1')),
            const Offset(-160.0, -40.0),
          );
          await tester.pumpAndSettle();

          expect(
            hasSongAutomationLaneInSource(controller.sourceCode, 'lead.cutoff'),
            isTrue,
          );
          final parsedPts = parseSongAutomationLaneFromSource(
            controller.sourceCode,
            'lead.cutoff',
            beatsPerBar: 4.0,
          );
          expect(
            parsedPts.length,
            equals(2),
            reason:
                'Moving a point on an unmaterialized lane must persist endpoint 0 alongside the moved point',
          );
          expect(parsedPts[0].beat, closeTo(0.0, 1e-4));
          expect(parsedPts[0].value, closeTo(1200.0, 25.0));
          expect(parsedPts[1].beat, lessThan(15.0));
          expect(parsedPts[1].value, greaterThan(2200.0));

          // Reload saved sourceCode -> both endpoints survive reload!
          final savedCode = controller.sourceCode;
          controller.dispatchStudioEvent(const <String, Object?>{
            'event_kind': 'jj_undo',
          });
          await tester.pumpAndSettle();
          expect(
            hasSongAutomationLaneInSource(controller.sourceCode, 'lead.cutoff'),
            isFalse,
            reason:
                'Single undo must revert the newly materialized lane cleanly',
          );

          controller.loadScript(
            savedCode,
            quantized: false,
            isProjectSwitch: true,
          );
          controller.selectInstrument('lead');
          await tester.pumpAndSettle();
          if (find.byType(AutomationLanesView).evaluate().isEmpty) {
            await tester.tap(find.byKey(BottomDetailTrayKeys.tabAutomation));
            await tester.pumpAndSettle();
          }
          final reloadedPts =
              tester
                  .widget<AutomationLanesView>(find.byType(AutomationLanesView))
                  .lanes
                  .first
                  .points;
          expect(reloadedPts.length, equals(2));
          expect(reloadedPts[0].beat, closeTo(0.0, 1e-4));
          expect(reloadedPts[0].value, closeTo(1200.0, 25.0));
          expect(reloadedPts[1].value, greaterThan(2200.0));
        },
      );
    },
  );
}
